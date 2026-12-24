/** What a note declares and refers to, read from the syntax tree. */
import type { SyntaxNode, SyntaxNodeRef, Tree } from "@lezer/common";
import { frontmatterRange, parseNote } from "./grammar";
import { classifyUrl } from "./links";

export interface Heading {
  level: number;
  /** What is seen, without marks. */
  text: string;
  /** As written, which is what the core and the links use. */
  raw: string;
  /** Starts at 1. */
  line: number;
  from: number;
}
export interface NoteScan {
  /** Notes and files, as written and without the alias. */
  links: { target: string; embed: boolean; from: number }[];
  tags: string[];
  headings: Heading[];
  blocks: { id: string; line: number; from: number }[];
  /** Whether each task is done; any state but a space counts. */
  tasks: boolean[];
}

export const childrenOf = (node: SyntaxNode): SyntaxNode[] => {
  const out: SyntaxNode[] = [];
  for (let c = node.firstChild; c; c = c.nextSibling) out.push(c);
  return out;
};
export const headingLevel = (name: string) => (name.startsWith("ATXHeading") ? Number(name.slice(10)) : name.startsWith("SetextHeading") ? Number(name.slice(13)) : 0) || 0;

const HIDDEN = /Mark$|^(URL|LinkTitle|LinkLabel|NoteComment|Comment|BlockId|HTMLTag|FootnoteRef|InlineFootnote|WikiTarget)$/;
/** Visible text of an inline node. */
export function plainText(node: SyntaxNode, body: string): string {
  let out = "";
  let at = node.from;
  for (const c of childrenOf(node)) {
    out += body.slice(at, c.from);
    at = c.to;
    if (c.name === "Escape") out += body.slice(c.from + 1, c.to);
    else if (c.name === "URL" && node.name !== "Link" && node.name !== "Image") out += body.slice(c.from, c.to);
    else if (c.name === "WikiTarget" && !node.getChild("WikiAlias")) out += body.slice(c.from, c.to);
    else if (!HIDDEN.test(c.name)) out += c.firstChild ? plainText(c, body) : body.slice(c.from, c.to);
  }
  return out + body.slice(at, node.to);
}
export const headingText = (node: SyntaxNode, body: string) => plainText(node, body).replace(/\s+/g, " ").trim();

function rawHeading(node: SyntaxNode, body: string): string {
  const marks = node.getChildren("HeaderMark");
  const setext = node.name.startsWith("Setext");
  const from = setext ? node.from : marks[0].to;
  const to = setext ? marks[0].from : (marks[1]?.from ?? node.to);
  return body.slice(from, to).trim();
}

/** Line numbers for increasing positions, without splitting the text. */
export function lineCounter(body: string) {
  let line = 1;
  let next = body.indexOf("\n");
  return (pos: number) => {
    while (next >= 0 && next < pos) {
      line++;
      next = body.indexOf("\n", next + 1);
    }
    return line;
  };
}

export function headingsOf(tree: Tree, body: string): Heading[] {
  const out: Heading[] = [];
  const lineAt = lineCounter(body);
  tree.iterate({
    enter(n: SyntaxNodeRef) {
      const level = headingLevel(n.name);
      if (level) out.push({ level, text: headingText(n.node, body), raw: rawHeading(n.node, body), line: lineAt(n.from), from: n.from });
      return !level && (n.type.isAnonymous || /^(Document|Blockquote|BulletList|OrderedList|ListItem|FootnoteDefinition)$/.test(n.name));
    },
  });
  return out;
}

const inLink = (node: SyntaxNode) => {
  for (let n = node.parent; n; n = n.parent) if (n.name === "Link" || n.name === "Image") return !!n.getChild("URL");
  return false;
};

export function scanNote(body: string, tree: Tree = parseNote(body)): NoteScan {
  const scan: NoteScan = { links: [], tags: [], headings: headingsOf(tree, body), blocks: [], tasks: [] };
  const lineAt = lineCounter(body);
  tree.iterate({
    enter(n) {
      const text = () => body.slice(n.from, n.to);
      if (n.name === "WikiTarget") scan.links.push({ target: text().trim(), embed: n.node.parent?.name === "WikiEmbed", from: n.from });
      else if (n.name === "URL" && /^(Link|Image)$/.test(n.node.parent?.name ?? "")) {
        const link = classifyUrl(text());
        if (link.type === "note" && link.target) scan.links.push({ target: link.target, embed: n.node.parent?.name === "Image", from: n.from });
      } else if (n.name === "NoteTag") {
        // The text of a link is not a place for tags.
        if (!inLink(n.node)) scan.tags.push(text().slice(1));
      } else if (n.name === "TaskMarker") scan.tasks.push(text()[1] !== " ");
      else if (n.name === "BlockId" && n.node.parent?.name !== "TableCell") scan.blocks.push({ id: text().slice(1), line: lineAt(n.from), from: n.from });
    },
  });
  return scan;
}

/** How Obsidian compares headings: without the characters a link cannot have. */
export const headingKey = (text: string) => text.replace(/[#|^:%[\]\\]/g, " ").replace(/\s+/g, " ").trim().toLowerCase();

export interface Section {
  from: number;
  to: number;
  /** Set for a block, which may be inside a list. */
  node?: SyntaxNode;
}
const CONTAINER = /^(Document|Blockquote|BulletList|OrderedList|FootnoteDefinition)$/;

/** Range of `#heading`, `#parent#child` or `#^block`; `null` if it does not exist. */
export function sectionOf(tree: Tree, body: string, subpath: string): Section | null {
  if (subpath.startsWith("#^")) {
    const id = subpath.slice(2).toLowerCase();
    let found: SyntaxNode | null = null;
    tree.iterate({
      enter: (n) => {
        if (!found && n.name === "BlockId" && body.slice(n.from + 1, n.to).toLowerCase() === id) found = n.node;
        return !found;
      },
    });
    let node = found as SyntaxNode | null;
    if (!node) return null;
    const own = node.parent!;
    // An id alone in its paragraph is for the block above.
    if (own.name === "Paragraph" && !body.slice(own.from, node.from).trim() && own.prevSibling) node = own.prevSibling;
    else {
      while (node.parent && !CONTAINER.test(node.parent.name)) node = node.parent;
    }
    return { from: node.from, to: node.to, node };
  }
  const parts = subpath.split("#").map(headingKey).filter(Boolean);
  if (!parts.length) return null;
  const headings = headingsOf(tree, body);
  let start = 0;
  let level = 0;
  let last = -1;
  for (const part of parts) {
    const at = headings.findIndex((h, i) => i >= start && h.level > level && (headingKey(h.raw) === part || headingKey(h.text) === part));
    if (at < 0) return null;
    last = at;
    level = headings[at].level;
    start = at + 1;
  }
  const end = headings.slice(last + 1).find((h) => h.level <= level);
  return { from: headings[last].from, to: end?.from ?? body.length };
}

/** Text without the properties and with only `\n` as line break. */
export const normalizeEol = (text: string) => (text.includes("\r") ? text.replace(/\r\n?/g, "\n") : text);
export function stripFrontmatter(body: string): string {
  const end = frontmatterRange(body);
  return end < 0 ? body : body.slice(end).replace(/^\n/, "");
}
export function countWords(text: string): { words: number; characters: number } {
  // Ideographs count one by one, because they are not separated by spaces.
  const words = text.match(/[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]|[\p{L}\p{N}][\p{L}\p{N}\p{M}'’_-]*/gu)?.length ?? 0;
  return { words, characters: text.length };
}
