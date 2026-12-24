/** Markdown for reading: Vue nodes made from the syntax tree, never from HTML text (ADR 0072). */
import type { SyntaxNode, Tree } from "@lezer/common";
import { h, type VNode, type VNodeArrayChildren } from "vue";
import CodeBlock from "@/components/notes/editor/CodeBlock.vue";
import EntityChip from "@/components/notes/editor/EntityChip.vue";
import ExternalLink from "@/components/notes/editor/ExternalLink.vue";
import MathView from "@/components/notes/editor/MathView.vue";
import NoteCallout from "@/components/notes/editor/NoteCallout.vue";
import NoteEmbed from "@/components/notes/editor/NoteEmbed.vue";
import NoteLink from "@/components/notes/editor/NoteLink.vue";
import RemoteImage from "@/components/notes/editor/RemoteImage.vue";
import TagLink from "@/components/notes/editor/TagLink.vue";
import { blockComponent } from "./blocks";
import { calloutOf } from "./callouts";
import type { NoteContext } from "./context";
import { parseNote } from "./grammar";
import { decodeEntity, htmlDepth, htmlPieces } from "./html";
import { classifyUrl, imageSize, targetLabel } from "./links";
import { childrenOf, headingLevel, plainText } from "./scan";

export interface RenderDoc {
  body: string;
  tree: Tree;
  /** `[label]: url`, by the label in lower case. */
  refs: Map<string, string>;
  /** In the order of the first reference. `node` has the text; none for a reference without a definition. */
  notes: { label: string; node: SyntaxNode | null }[];
  numbers: Map<string, number>;
}
const labelKey = (text: string) => text.replace(/^\[|\]$/g, "").replace(/\s+/g, " ").trim().toLowerCase();

export function prepare(body: string): RenderDoc {
  const tree = parseNote(body);
  const doc: RenderDoc = { body, tree, refs: new Map(), notes: [], numbers: new Map() };
  const definitions = new Map<string, SyntaxNode>();
  const order: { label: string; node: SyntaxNode | null }[] = [];
  tree.iterate({
    enter(n) {
      if (n.name === "LinkReference") {
        const label = n.node.getChild("LinkLabel");
        const url = n.node.getChild("URL");
        const key = label && labelKey(body.slice(label.from, label.to));
        if (key && url && !doc.refs.has(key)) doc.refs.set(key, body.slice(url.from, url.to));
        return false;
      }
      if (n.name === "FootnoteDefinition") {
        const label = body.slice(n.from + 2, body.indexOf("]", n.from)).toLowerCase();
        if (!definitions.has(label)) definitions.set(label, n.node);
      } else if (n.name === "FootnoteRef") order.push({ label: body.slice(n.from + 2, n.to - 1).toLowerCase(), node: null });
      else if (n.name === "InlineFootnote") order.push({ label: `^${n.from}`, node: n.node });
      return true;
    },
  });
  for (const { label, node } of order) {
    if (doc.numbers.has(label)) continue;
    const found = node ?? definitions.get(label) ?? null;
    if (!found) continue;
    doc.notes.push({ label, node: found });
    doc.numbers.set(label, doc.notes.length);
  }
  return doc;
}

type Child = VNode | string;
/** Collects children, with the HTML tags that are open. */
class Out {
  private readonly stack: { tag: string; kids: Child[] }[] = [{ tag: "", kids: [] }];
  private get top() {
    return this.stack[this.stack.length - 1].kids;
  }
  /** True right after a line break, where spaces do not count. */
  get fresh() {
    const last = this.top.at(-1);
    return last === undefined || (typeof last !== "string" && last.type === "br");
  }
  push(child: Child) {
    if (child !== "") this.top.push(child);
  }
  html(raw: string) {
    for (const p of htmlPieces(raw)) {
      if (p.type === "text") this.push(p.text);
      else if (p.type === "void") this.push(h(p.tag));
      else if (p.type === "open") this.stack.push({ tag: p.tag, kids: [] });
      else if (!this.stack.some((s) => s.tag === p.tag)) this.push(p.text);
      else while (this.close() !== p.tag);
    }
  }
  private close() {
    const { tag, kids } = this.stack.pop()!;
    this.push(h(tag, kids));
    return tag;
  }
  done(): Child[] {
    while (this.stack.length > 1) this.close();
    return this.top;
  }
}

const SIMPLE: Record<string, string> = { Emphasis: "em", StrongEmphasis: "strong", Strikethrough: "s", Highlight: "mark" };
const SILENT = /^(LinkReference|FootnoteDefinition|NoteCommentBlock|CommentBlock|ProcessingInstructionBlock|Frontmatter)$/;

export class Renderer {
  constructor(
    private readonly doc: RenderDoc,
    private readonly ctx: Pick<NoteContext, "toggleTask" | "compact">,
  ) {}
  private text(node: { from: number; to: number }) {
    return this.doc.body.slice(node.from, node.to);
  }

  /** Inline content of `node` between two positions. */
  inline(node: SyntaxNode, from = node.from, to = node.to): Child[] {
    const out = new Out();
    this.fill(out, node, from, to);
    return out.done();
  }
  private fill(out: Out, node: SyntaxNode, from: number, to: number) {
    let at = from;
    const plain = (end: number) => {
      // A line break in the source is a line break on the screen, as in Obsidian.
      this.doc.body.slice(at, end).split("\n").forEach((line, i) => {
        if (i) out.push(h("br"));
        out.push(out.fresh && at > node.from ? line.trimStart() : line);
      });
    };
    for (const c of childrenOf(node)) {
      if (c.to <= from) continue;
      if (c.from >= to) break;
      plain(c.from);
      at = c.to;
      this.node(out, c);
    }
    if (at < to) plain(to);
  }
  private node(out: Out, n: SyntaxNode) {
    const { name } = n;
    if (Object.hasOwn(SIMPLE, name)) return out.push(h(SIMPLE[name], this.inline(n)));
    switch (name) {
      case "InlineCode": {
        const marks = n.getChildren("CodeMark");
        const code = this.doc.body.slice(marks[0].to, marks.at(-1)!.from).replace(/\n/g, " ");
        return out.push(h("code", /^ .*[^ ].* $/.test(code) ? code.slice(1, -1) : code));
      }
      case "Escape":
        return out.push(this.doc.body.slice(n.from + 1, n.to));
      case "Entity":
        return out.push(decodeEntity(this.text(n)));
      case "HardBreak":
        return out.push(h("br"));
      case "HTMLTag":
        return out.html(this.text(n));
      case "WikiLink":
      case "WikiEmbed":
        return out.push(this.wiki(n));
      case "Link":
      case "Image":
        return out.push(this.link(n));
      case "Autolink":
      case "URL": {
        const url = this.text(n).replace(/^<|>$/g, "");
        return out.push(this.linkTo(url, [url]));
      }
      case "NoteTag":
        return out.push(h(TagLink, { tag: this.text(n).slice(1) }));
      case "InlineMath": {
        const [open, close] = n.getChildren("MathMark");
        return out.push(h(MathView, { tex: this.doc.body.slice(open.to, close.from), display: open.to - open.from === 2 }));
      }
      case "FootnoteRef":
        return out.push(this.reference(this.doc.body.slice(n.from + 2, n.to - 1).toLowerCase(), this.text(n)));
      case "InlineFootnote":
        return out.push(this.reference(`^${n.from}`, ""));
      case "CalloutMark":
        return out.push(this.text(n));
      case "NoteComment":
      case "Comment":
      case "ProcessingInstruction":
      case "TaskMarker":
        return;
      case "BlockId":
        // In a cell it does not name anything.
        if (n.parent?.name === "TableCell") out.push(this.text(n));
        return;
      default:
        if (name.endsWith("Mark")) return;
        out.push(this.text(n));
    }
  }
  private reference(label: string, source: string): Child {
    const number = this.doc.numbers.get(label);
    if (!number) return source;
    return h("sup", { class: "md-footnote-ref" }, h("a", { role: "link", tabindex: 0, "data-footnote": number, "data-ref": number }, String(number)));
  }
  private wiki(n: SyntaxNode): VNode {
    const target = this.text(n.getChild("WikiTarget")!).trim();
    const alias = n.getChild("WikiAlias");
    const label = alias ? this.text(alias).trim() : "";
    if (n.name === "WikiEmbed") return h(NoteEmbed, { target, label });
    return h(NoteLink, { target }, () => label || targetLabel(target));
  }
  private linkTo(url: string, content: VNodeArrayChildren, title?: string): VNode {
    const link = classifyUrl(url);
    if (link.type === "entity") return h(EntityChip, { kind: link.kind, id: link.id }, () => content);
    if (link.type === "note") return h(NoteLink, { target: link.target, title }, () => content);
    return h(ExternalLink, { url: link.url, blocked: link.type === "blocked", title }, () => content);
  }
  private link(n: SyntaxNode): Child {
    const image = n.name === "Image";
    const [open, close] = n.getChildren("LinkMark");
    const direct = n.getChild("URL");
    const label = n.getChild("LinkLabel");
    const inner = close ? this.doc.body.slice(open.to, close.from) : "";
    const own = labelKey(label ? this.text(label) : "") || labelKey(inner);
    const url = direct ? this.text(direct) : this.doc.refs.get(own);
    // `[text]` without a definition is only text; `[text]()` is a link to nowhere.
    if (url === undefined) return direct || /\]\(\s*\)$/.test(this.text(n)) ? h("span", this.inline(n, open.to, close.from)) : h("span", ["[", ...this.inline(n, open.to, close.from), this.doc.body.slice(close.from, n.to)]);
    const quoted = n.getChild("LinkTitle");
    const title = quoted ? this.text(quoted).slice(1, -1) : undefined;
    if (!image) return this.linkTo(url, this.inline(n, open.to, close.from), title);
    const parts = inner.split("|");
    const size = parts.length > 1 || /^\d+(x\d+)?$/.test(inner) ? imageSize(parts.at(-1)!) : null;
    const alt = size ? parts.slice(0, -1).join("|") : inner;
    const link = classifyUrl(url);
    if (link.type === "note") return h(NoteEmbed, { target: link.target, label: size ? parts.at(-1)!.trim() : "", alt });
    return h(RemoteImage, { url: link.type === "entity" ? url : link.url, blocked: link.type !== "external", alt });
  }

  blocks(nodes: readonly SyntaxNode[]): Child[] {
    const out = new Out();
    for (const n of nodes) {
      if (n.name === "HTMLBlock") out.html(this.text(n).replace(/\n/g, " "));
      else {
        const block = this.block(n);
        if (block) out.push(block);
      }
    }
    return out.done();
  }
  block(n: SyntaxNode): Child | null {
    const at = { "data-pos": n.from };
    const level = headingLevel(n.name);
    if (level) return h(`h${level}`, { ...at, tabindex: -1 }, trimmed(this.inline(n)));
    if (SILENT.test(n.name)) return null;
    switch (n.name) {
      case "Paragraph":
      case "Task": {
        const kids = trimmed(this.inline(n));
        return kids.length ? h(n.getChild("WikiEmbed") || n.getChild("Image") ? "div" : "p", { ...at, class: "md-p" }, kids) : null;
      }
      case "BulletList":
      case "OrderedList": {
        const start = Number.parseInt(this.text(n.firstChild?.firstChild ?? n), 10);
        return h(n.name === "BulletList" ? "ul" : "ol", { ...at, start: n.name === "OrderedList" && start !== 1 ? start : undefined, class: this.isLoose(n) && "md-loose" }, n.getChildren("ListItem").map((item) => this.item(item)));
      }
      case "ListItem":
        return h(n.parent?.name === "OrderedList" ? "ol" : "ul", { start: Number.parseInt(this.text(n.firstChild ?? n), 10) || undefined }, [this.item(n)]);
      case "Blockquote":
        return this.quote(n);
      case "HorizontalRule":
        return h("hr", at);
      case "FencedCode": {
        const info = n.getChild("CodeInfo");
        return this.code(n, info ? this.text(info) : "");
      }
      case "CodeBlock":
        return this.code(n, "");
      case "BlockMath": {
        const [open, close] = n.getChildren("MathMark") as (SyntaxNode | undefined)[];
        return h(MathView, { ...at, tex: this.doc.body.slice(open?.to ?? n.from, close?.from ?? n.to), display: true });
      }
      case "Table":
        return this.table(n);
      default:
        return h("p", { ...at, class: "md-p" }, this.text(n));
    }
  }
  private isLoose(list: SyntaxNode) {
    return list.getChildren("ListItem").some((item) => {
      const kids = childrenOf(item).filter((c) => !c.name.endsWith("Mark"));
      return (item.nextSibling && /\n[ \t>]*\n/.test(this.doc.body.slice(item.to, item.nextSibling.from))) || kids.some((c, i) => i > 0 && c.name === "Paragraph" && kids[i - 1].name === "Paragraph");
    });
  }
  private item(item: SyntaxNode): VNode {
    const marker = item.getChild("Task")?.getChild("TaskMarker");
    const content = this.blocks(childrenOf(item).filter((c) => !c.name.endsWith("Mark")));
    if (!marker) return h("li", { "data-pos": item.from }, content);
    const state = this.doc.body.charAt(marker.from + 1);
    const { toggleTask } = this.ctx;
    const box = h("input", {
      type: "checkbox",
      class: "md-check",
      checked: state !== " ",
      disabled: !toggleTask,
      "aria-label": plainText(item.getChild("Task")!, this.doc.body).replace(/^\[.\]/, "").trim(),
      onChange: (e: Event) => toggleTask?.(marker.from, (e.target as HTMLInputElement).checked),
    });
    return h("li", { "data-pos": item.from, class: "md-task", "data-task": state === " " ? undefined : state }, [box, h("div", { class: "min-w-0 flex-1" }, content)]);
  }
  private quote(n: SyntaxNode): VNode {
    const callout = calloutOf(n, this.doc.body);
    const kids = childrenOf(n).filter((c) => c.name !== "QuoteMark");
    if (!callout) return h("blockquote", { "data-pos": n.from }, this.blocks(kids));
    const { title, paragraph } = callout;
    const heading = trimmed(this.inline(paragraph, title.from, title.to));
    const first = title.to < paragraph.to ? trimmed(this.inline(paragraph, title.to, paragraph.to)) : [];
    const content = [...(first.length ? [h("p", { class: "md-p" }, first)] : []), ...this.blocks(kids.slice(kids.findIndex((k) => k.from === paragraph.from) + 1))];
    return h(NoteCallout, { "data-pos": n.from, type: callout.type, fold: callout.fold }, { title: () => (heading.length ? heading : callout.label), ...(content.length ? { default: () => content } : {}) });
  }
  private code(n: SyntaxNode, info: string): VNode {
    const code = codeText(n, this.doc.body);
    const special = blockComponent(info, code);
    if (special) return h(special.component, { "data-pos": n.from, ...special.props });
    return h(CodeBlock, { "data-pos": n.from, code, info });
  }
  private table(n: SyntaxNode): VNode {
    const align = tableAlign(this.doc.body, n);
    const row = (r: SyntaxNode, tag: string) => {
      const cells = tableCells(r, this.doc.body);
      return h("tr", align.map((a, i) => h(tag, { style: a && { textAlign: a }, "data-cell": cells[i]?.from }, cells[i]?.node ? this.inline(cells[i].node) : [])));
    };
    const header = n.getChild("TableHeader");
    return h("div", { class: "md-table", "data-pos": n.from }, h("table", [h("thead", header ? [row(header, "th")] : []), h("tbody", n.getChildren("TableRow").map((r) => row(r, "td")))]));
  }
  /** Notes at the end of the text. */
  footnotes(): VNode | null {
    if (!this.doc.notes.length) return null;
    return h("section", { class: "md-footnotes" }, [
      h("hr"),
      h("ol", this.doc.notes.map(({ node }, i) => {
        const back = h("a", { role: "link", tabindex: 0, class: "md-footnote-back", "data-back": i + 1 }, "\u21a9\ufe0e");
        const content = node!.name === "InlineFootnote" ? [h("p", { class: "md-p" }, this.inline(node!, node!.from + 2, node!.to - 1))] : this.blocks(childrenOf(node!).filter((c) => !c.name.endsWith("Mark")));
        return h("li", { "data-note": i + 1, tabindex: -1 }, [...content, back]);
      })),
    ]);
  }
}

/** Without spaces at the ends, left by the marks and ids that are not drawn. */
function trimmed(kids: Child[]): Child[] {
  const out = [...kids];
  while (out.length) {
    const first = out[0];
    if (typeof first !== "string" && first.type !== "br") break;
    const text = typeof first === "string" ? first.trimStart() : "";
    if (text) {
      out[0] = text;
      break;
    }
    out.shift();
  }
  while (out.length) {
    const last = out[out.length - 1];
    if (typeof last !== "string" && last.type !== "br") break;
    const text = typeof last === "string" ? last.trimEnd() : "";
    if (text) {
      out[out.length - 1] = text;
      break;
    }
    out.pop();
  }
  return out;
}

/** Content of a code block, without the quote and list marks around it. */
export function codeText(n: SyntaxNode, body: { slice(from: number, to: number): string }): string {
  const parts = n.getChildren("CodeText").map((c) => body.slice(c.from, c.to));
  return n.getChildren("CodeText").length > 1 && !parts.some((p) => p.includes("\n")) && n.name === "CodeBlock" ? parts.join("\n") : parts.join("");
}
export type Align = "left" | "center" | "right" | undefined;
export function tableAlign(body: { slice(from: number, to: number): string }, table: SyntaxNode): Align[] {
  const row = table.getChild("TableDelimiter");
  if (!row) return [];
  return body
    .slice(row.from, row.to)
    .trim()
    .replace(/^\||\|$/g, "")
    .split("|")
    .map((c) => c.trim())
    .map((c) => (c.startsWith(":") && c.endsWith(":") && c.length > 1 ? "center" : c.endsWith(":") ? "right" : c.startsWith(":") ? "left" : undefined));
}
/** Cells by column. The tree has no node for an empty one, so they are counted by the bars. */
export function tableCells(row: SyntaxNode, body: { slice(from: number, to: number): string }): { node: SyntaxNode | null; from: number }[] {
  const out: { node: SyntaxNode | null; from: number }[] = [];
  let pending = row.firstChild?.name === "TableDelimiter" ? null : row.from;
  let cell: SyntaxNode | null = null;
  const flush = () => {
    if (pending !== null) out.push({ node: cell, from: cell?.from ?? pending });
    cell = null;
  };
  for (const c of childrenOf(row)) {
    if (c.name === "TableDelimiter") {
      flush();
      pending = c.to;
    } else if (c.name === "TableCell") cell = c;
  }
  if (cell || (pending !== null && body.slice(pending, row.to).trim())) flush();
  return out;
}

/** Splits blocks so that an open `<details>` stays with what it contains. */
export function groupBlocks(nodes: readonly SyntaxNode[], body: string, size: number): SyntaxNode[][] {
  const out: SyntaxNode[][] = [];
  let group: SyntaxNode[] = [];
  let depth = 0;
  for (const n of nodes) {
    group.push(n);
    if (n.name === "HTMLBlock") depth = Math.max(0, depth + htmlDepth(body.slice(n.from, n.to)));
    if (group.length >= size && !depth) {
      out.push(group);
      group = [];
    }
  }
  if (group.length) out.push(group);
  return out;
}
