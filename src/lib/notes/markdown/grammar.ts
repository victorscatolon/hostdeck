/**
 * Obsidian's syntax on top of the Lezer grammar for GFM (ADR 0072). `crates/notes` reads the same
 * syntax for the index; both are tested against `crates/notes/tests/fixtures`.
 */
import { Autolink, parser, Strikethrough, Table, type BlockContext, type InlineContext, type Line, type LeafBlock, type MarkdownConfig } from "@lezer/markdown";
import type { Input } from "@lezer/common";

const HASH = 35, DOLLAR = 36, PERCENT = 37, EQUALS = 61, BANG = 33, OPEN = 91, CARET = 94;

/** Obsidian accepts any letter, digit or symbol that is not ASCII punctuation, except `_`, `-` and `/`. */
const TAG = /^#[^\s\u2000-\u206f\u2e00-\u2e7f'!"#$%&()*+,.:;<=>?@^`{|}~[\]\\]+/;
export const isTagName = (name: string) => name !== "" && TAG.exec(`#${name}`)?.[0].length === name.length + 1 && /[^\d/]/.test(name);
export const BLOCK_ID = /^\^([A-Za-z0-9-]+)[ \t]*$/;
const WIKI = /^!?\[\[((?:(?!\]\]|\[\[)[^\n])+)\]\]/;
const FOOTNOTE = /^\[\^([^\s\]]+)\]/;
const CALLOUT = /^\[!([^\]\n]+)\]([+-]?)/;
const FENCE_CLOSE = /^---[ \t]*$/;

const before = (cx: InlineContext, pos: number) => (pos > cx.offset ? cx.slice(pos - 1, pos) : "");
const rest = (cx: InlineContext, pos: number) => cx.slice(pos, cx.end);

const Wiki: MarkdownConfig = {
  defineNodes: ["WikiLink", "WikiEmbed", "WikiMark", "WikiTarget", "WikiAlias"],
  parseInline: [
    {
      name: "Wiki",
      before: "Link",
      parse(cx, next, pos) {
        const embed = next === BANG;
        const open = embed ? pos + 1 : pos;
        if (cx.char(open) !== OPEN || cx.char(open + 1) !== OPEN) return -1;
        const m = WIKI.exec(rest(cx, pos));
        if (!m || !m[1].split("|")[0].replace(/\\$/, "").trim()) return -1;
        const from = open + 2;
        const to = from + m[1].length;
        const bar = m[1].indexOf("|");
        // In a table the bar has to be escaped, and the escape is not part of the name.
        const target = bar < 0 ? to : from + bar - (m[1][bar - 1] === "\\" ? 1 : 0);
        const children = [cx.elt("WikiMark", pos, from), cx.elt("WikiTarget", from, target)];
        if (bar >= 0) children.push(cx.elt("WikiMark", target, from + bar + 1), cx.elt("WikiAlias", from + bar + 1, to));
        children.push(cx.elt("WikiMark", to, to + 2));
        return cx.addElement(cx.elt(embed ? "WikiEmbed" : "WikiLink", pos, to + 2, children));
      },
    },
  ],
};

const HighlightDelim = { resolve: "Highlight", mark: "HighlightMark" };
const Highlight: MarkdownConfig = {
  defineNodes: ["Highlight", "HighlightMark"],
  parseInline: [
    {
      name: "Highlight",
      after: "Emphasis",
      parse(cx, next, pos) {
        if (next !== EQUALS || cx.char(pos + 1) !== EQUALS || cx.char(pos + 2) === EQUALS || before(cx, pos) === "=") return -1;
        return cx.addDelimiter(HighlightDelim, pos, pos + 2, !/^\s?$/.test(cx.slice(pos + 2, pos + 3)), !/^\s?$/.test(before(cx, pos)));
      },
    },
  ],
};

/** Consumes lines until one matches `close`, or the end of the text. */
function blockUntil(cx: BlockContext, line: Line, type: string, mark: string, open: number, close: (text: string) => number) {
  const from = cx.lineStart + line.pos;
  const marks = [cx.elt(mark, from, from + open)];
  // Not in the types: how many of the quotes and lists around the block this line continues.
  const inside = line as Line & { depth: number };
  while (cx.nextLine() && inside.depth >= cx.depth) {
    const at = close(line.text.slice(line.basePos));
    if (at < 0) continue;
    const end = cx.lineStart + line.basePos + at;
    marks.push(cx.elt(mark, end, end + 2));
    const to = cx.lineStart + line.text.length;
    cx.nextLine();
    cx.addElement(cx.elt(type, from, to, marks));
    return true;
  }
  cx.addElement(cx.elt(type, from, cx.prevLineEnd(), marks));
  return true;
}
const opens = (line: Line, mark: string) => line.text.startsWith(mark, line.pos) && !line.text.includes(mark, line.pos + 2);
const pairs = (text: string, mark: string) => text.split(mark).length % 2 === 1;

const Comment: MarkdownConfig = {
  defineNodes: ["NoteComment", { name: "NoteCommentBlock", block: true }, "NoteCommentMark"],
  parseBlock: [
    {
      name: "NoteCommentBlock",
      before: "IndentedCode",
      parse: (cx, line) => (opens(line, "%%") ? blockUntil(cx, line, "NoteCommentBlock", "NoteCommentMark", 2, (t) => t.indexOf("%%")) : false),
      // A line that closes a comment opened in the paragraph does not start another one.
      endLeaf: (_, line, leaf) => opens(line, "%%") && pairs(leaf.content, "%%"),
    },
  ],
  parseInline: [
    {
      name: "NoteComment",
      before: "Escape",
      parse(cx, next, pos) {
        if (next !== PERCENT || cx.char(pos + 1) !== PERCENT) return -1;
        const end = rest(cx, pos + 2).indexOf("%%");
        if (end < 0) return -1;
        const to = pos + 4 + end;
        return cx.addElement(cx.elt("NoteComment", pos, to, [cx.elt("NoteCommentMark", pos, pos + 2), cx.elt("NoteCommentMark", to - 2, to)]));
      },
    },
  ],
};

const Tag: MarkdownConfig = {
  defineNodes: ["NoteTag", "BlockId"],
  parseInline: [
    {
      name: "NoteTag",
      parse(cx, next, pos) {
        if (next !== HASH || !/^\s?$/.test(before(cx, pos))) return -1;
        const m = TAG.exec(rest(cx, pos));
        const tag = m?.[0].replace(/\/+$/, "") ?? "";
        return isTagName(tag.slice(1)) ? cx.addElement(cx.elt("NoteTag", pos, pos + tag.length)) : -1;
      },
    },
    {
      name: "BlockId",
      parse(cx, next, pos) {
        if (next !== CARET || !/^\s?$/.test(before(cx, pos))) return -1;
        const m = BLOCK_ID.exec(rest(cx, pos));
        return m ? cx.addElement(cx.elt("BlockId", pos, pos + 1 + m[1].length)) : -1;
      },
    },
  ],
};

const Footnote: MarkdownConfig = {
  defineNodes: [
    "FootnoteRef",
    "InlineFootnote",
    "FootnoteMark",
    {
      name: "FootnoteDefinition",
      block: true,
      composite(_, line, value) {
        if (line.indent < line.baseIndent + value && line.next > -1) return false;
        line.moveBaseColumn(line.baseIndent + value);
        return true;
      },
    },
  ],
  parseBlock: [
    {
      name: "FootnoteDefinition",
      before: "LinkReference",
      parse(cx, line) {
        const m = /^\[\^([^\s\]]+)\]:[ \t]*/.exec(line.text.slice(line.pos));
        if (!m || line.indent >= line.baseIndent + 4) return false;
        const from = cx.lineStart + line.pos;
        cx.startComposite("FootnoteDefinition", line.pos, 2);
        cx.addElement(cx.elt("FootnoteMark", from, from + m[1].length + 4));
        line.moveBase(line.pos + m[0].length);
        return null;
      },
      endLeaf: (_, line) => /^\[\^[^\s\]]+\]:/.test(line.text.slice(line.pos)),
    },
  ],
  parseInline: [
    {
      name: "FootnoteRef",
      before: "Link",
      parse(cx, next, pos) {
        if (next === OPEN && cx.char(pos + 1) === CARET) {
          const m = FOOTNOTE.exec(rest(cx, pos));
          return m ? cx.addElement(cx.elt("FootnoteRef", pos, pos + m[0].length)) : -1;
        }
        if (next !== CARET || cx.char(pos + 1) !== OPEN) return -1;
        const text = rest(cx, pos + 2);
        let depth = 1;
        for (let i = 0; i < text.length; i++) {
          if (text[i] === "\\") i++;
          else if (text[i] === "[") depth++;
          else if (text[i] === "]" && --depth === 0) {
            const to = pos + 2 + i;
            const inner = cx.parser.parseInline(text.slice(0, i), pos + 2);
            return cx.addElement(cx.elt("InlineFootnote", pos, to + 1, [cx.elt("FootnoteMark", pos, pos + 2), ...inner, cx.elt("FootnoteMark", to, to + 1)]));
          }
        }
        return -1;
      },
    },
  ],
};

const MathSyntax: MarkdownConfig = {
  defineNodes: ["InlineMath", { name: "BlockMath", block: true }, "MathMark"],
  parseBlock: [
    {
      name: "BlockMath",
      before: "IndentedCode",
      parse(cx, line) {
        if (!line.text.startsWith("$$", line.pos) || line.indent >= line.baseIndent + 4) return false;
        const text = line.text.slice(line.pos).trimEnd();
        if (!text.includes("$$", 2)) return blockUntil(cx, line, "BlockMath", "MathMark", 2, (t) => t.indexOf("$$"));
        // `$$x$$` alone in the line; with text around it, the paragraph handles it.
        if (text.length < 5 || text.indexOf("$$", 2) !== text.length - 2) return false;
        const from = cx.lineStart + line.pos;
        const to = from + text.length;
        cx.nextLine();
        cx.addElement(cx.elt("BlockMath", from, to, [cx.elt("MathMark", from, from + 2), cx.elt("MathMark", to - 2, to)]));
        return true;
      },
      endLeaf: (_, line, leaf) => opens(line, "$$") && pairs(leaf.content, "$$"),
    },
  ],
  parseInline: [
    {
      name: "InlineMath",
      before: "Escape",
      parse(cx, next, pos) {
        if (next !== DOLLAR) return -1;
        const m = /^(?:(\$\$)((?:[^$\\]|\\[\s\S])+?)\$\$|(\$)(?![\s$])((?:[^$\\]|\\[\s\S])*?[^\s$\\]|(?:[^$\\]|\\[\s\S])*?\\[^\s])\$(?!\d))/.exec(rest(cx, pos));
        if (!m) return cx.char(pos + 1) === DOLLAR ? pos + 2 : -1;
        const size = m[1] ? 2 : 1;
        const to = pos + m[0].length;
        return cx.addElement(cx.elt("InlineMath", pos, to, [cx.elt("MathMark", pos, pos + size), cx.elt("MathMark", to - size, to)]));
      },
    },
  ],
};

const Callout: MarkdownConfig = {
  // Whether it is in a quote is for whoever reads the tree to check: see `calloutOf`.
  defineNodes: ["CalloutMark"],
  parseInline: [
    {
      name: "CalloutMark",
      before: "Link",
      parse(cx, next, pos) {
        if (next !== OPEN || pos !== cx.offset || cx.char(pos + 1) !== BANG) return -1;
        const m = CALLOUT.exec(rest(cx, pos));
        return m ? cx.addElement(cx.elt("CalloutMark", pos, pos + m[0].length)) : -1;
      },
    },
  ],
};

/** End of the properties at the top of the text, without the line break; -1 if there are none. */
function frontmatterEnd(read: (from: number, to: number) => string, length: number): number {
  const LIMIT = 256 * 1024;
  const text = read(0, Math.min(length, LIMIT));
  const first = text.indexOf("\n");
  if (first < 0 || !FENCE_CLOSE.test(text.slice(0, first).replace(/^\ufeff|\r$/g, ""))) return -1;
  for (let at = first + 1; at <= text.length; ) {
    const nl = text.indexOf("\n", at);
    const end = nl < 0 ? text.length : nl;
    const line = text.slice(at, end).replace(/\r$/, "");
    if (FENCE_CLOSE.test(line)) return at + line.length;
    if (nl < 0) return -1;
    at = nl + 1;
  }
  return -1;
}
export const frontmatterRange = (text: string) => frontmatterEnd((a, b) => text.slice(a, b), text.length);

const Frontmatter: MarkdownConfig = {
  defineNodes: [{ name: "Frontmatter", block: true }],
  parseBlock: [
    {
      name: "Frontmatter",
      before: "LinkReference",
      parse(cx, line) {
        if (cx.lineStart !== 0 || cx.depth > 1 || !FENCE_CLOSE.test(line.text.replace(/^\ufeff/, ""))) return false;
        // Private, but there is no other way to look ahead: without the closing line it is a rule.
        const { input } = cx as unknown as { input: Input };
        const end = frontmatterEnd((a, b) => input.read(a, b), input.length);
        if (end < 0) return false;
        while (cx.lineStart + line.text.length < end) if (!cx.nextLine()) break;
        cx.nextLine();
        cx.addElement(cx.elt("Frontmatter", 0, end));
        return true;
      },
    },
  ],
};

/** Like the one of GFM, but any character can be the state: `[-]`, `[/]`, `[?]`. */
const Task: MarkdownConfig = {
  defineNodes: [{ name: "Task", block: true }, "TaskMarker"],
  parseBlock: [
    {
      name: "TaskList",
      after: "SetextHeading",
      leaf(cx, leaf) {
        if (!/^\[[^\n]\][ \t]/.test(leaf.content) || cx.parentType().name !== "ListItem") return null;
        return {
          nextLine: () => false,
          finish(context: BlockContext, block: LeafBlock) {
            const { start, content } = block;
            const text = context.parser.parseInline(content.slice(3), start + 3);
            context.addLeafElement(block, context.elt("Task", start, start + content.length, [context.elt("TaskMarker", start, start + 3), ...text]));
            return true;
          },
        };
      },
    },
  ],
};

export const noteSyntax = [Table, Strikethrough, Autolink, Task, Frontmatter, Comment, MathSyntax, Footnote, Wiki, Callout, Highlight, Tag];
export const noteParser = parser.configure(noteSyntax);
export const parseNote = (text: string) => noteParser.parse(text);
