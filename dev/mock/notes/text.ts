/** Reads the text of a note: links, tags, properties and anchors. Approximate; the real core has a parser. */
import { parse } from "yaml";
import type { NoteAnchors } from "@/ipc/bindings/NoteAnchors";
import type { NoteFormat } from "@/ipc/bindings/NoteFormat";
import type { NoteMatch } from "@/ipc/bindings/NoteMatch";

export interface Link {
  /** As written, without the alias. */
  target: string;
  embed: boolean;
  /** Position of the target in the body. */
  at: number;
  kind: "wiki" | "markdown" | "canvas";
}
export interface Parsed {
  links: Link[];
  tags: string[];
  aliases: string[];
  props: Record<string, unknown>;
  anchors: NoteAnchors;
  /** Body with code, comments and links blanked, at the same positions. */
  prose: string;
}

const blank = (s: string) => s.replace(/[^\n]/g, " ");
const strings = (v: unknown): string[] => (Array.isArray(v) ? v.flatMap(strings) : typeof v === "string" ? v.split(",").map((s) => s.trim()).filter(Boolean) : typeof v === "number" ? [String(v)] : []);
const FRONT = /^---\n([\s\S]*?\n)?---(?:\n|$)/;

export function yaml(text: string): unknown {
  return parse(text, { logLevel: "silent" });
}

export function parseNote(format: NoteFormat, body: string): Parsed {
  const none: Parsed = { links: [], tags: [], aliases: [], props: {}, anchors: { headings: [], blocks: [] }, prose: "" };
  if (format === "base") return none;
  if (format === "canvas") return parseCanvas(body, none);
  const front = FRONT.exec(body);
  let props: Record<string, unknown> = {};
  try {
    const value = front?.[1] ? yaml(front[1]) : null;
    if (value && typeof value === "object" && !Array.isArray(value)) props = value as Record<string, unknown>;
  } catch {
    // Half typed: a note without properties.
  }
  const visible = body
    .replace(/^( *)(`{3,}|~{3,})[^\n]*\n[\s\S]*?(?:^ *\2[`~]*[ \t]*$|$(?![\s\S]))/gm, blank)
    .replace(/(`+)(?!`)[^\n]*?[^`\n]\1(?!`)/g, blank)
    .replace(/%%[\s\S]*?%%/g, blank);
  const links: Link[] = [];
  let prose = visible.replace(/(!?)\[\[([^\]\n|]+)(\|[^\]\n]*)?\]\]/g, (all: string, bang: string, target: string, _alias: string, at: number) => {
    links.push({ target: target.replace(/\\$/, ""), embed: bang === "!", at: at + bang.length + 2, kind: "wiki" });
    return blank(all);
  });
  prose = prose.replace(/(!?)\[([^\]\n]*)\]\(<?([^)>\n]+)>?\)/g, (all: string, bang: string, _label: string, target: string, at: number) => {
    if (!/^[a-z][\w+.-]*:/i.test(target)) links.push({ target, embed: bang === "!", at: at + all.lastIndexOf(target), kind: "markdown" });
    return blank(all);
  });
  const start = front?.[0].length ?? 0;
  const headings: NoteAnchors["headings"] = [];
  const blocks: NoteAnchors["blocks"] = [];
  const lines = visible.split("\n");
  const first = start ? body.slice(0, start).split("\n").length - 1 : 0;
  for (let i = first; i < lines.length; i++) {
    const heading = /^(#{1,6})\s+(.+?)\s*#*\s*$/.exec(lines[i]);
    if (heading) headings.push({ level: heading[1].length, text: heading[2], line: i + 1 });
    const block = /(?:^|\s)\^([A-Za-z0-9-]+)\s*$/.exec(lines[i]);
    if (block) blocks.push({ id: block[1], line: i + 1 });
  }
  prose = blank(prose.slice(0, start)) + prose.slice(start);
  const inline = [...prose.matchAll(/(?<=^|\s)#([\p{L}\p{N}_/-]*[\p{L}_/-][\p{L}\p{N}_/-]*)/gu)].map((m) => m[1]);
  const tags = unique([...strings(props.tags ?? props.tag).map((t) => t.replace(/^#/, "")), ...inline]);
  return { links, tags, aliases: strings(props.aliases ?? props.alias), props, anchors: { headings, blocks }, prose };
}

function parseCanvas(body: string, none: Parsed): Parsed {
  const links: Link[] = [];
  try {
    const { nodes = [] } = JSON.parse(body || "{}") as { nodes?: { type: string; file?: string; subpath?: string; text?: string }[] };
    for (const node of nodes) {
      if (node.type === "file" && node.file) links.push({ target: node.file + (node.subpath ?? ""), embed: true, at: Math.max(0, body.indexOf(JSON.stringify(node.file)) + 1), kind: "canvas" });
      if (node.type === "text" && node.text) for (const l of parseNote("markdown", node.text).links) links.push({ ...l, at: body.indexOf(l.kind === "wiki" ? `[[${l.target}` : `](${l.target}`) + 2 });
    }
  } catch {
    return none;
  }
  return { ...none, links };
}

export function unique(list: string[]): string[] {
  const seen = new Map<string, string>();
  for (const s of list) if (!seen.has(s.toLowerCase())) seen.set(s.toLowerCase(), s);
  return [...seen.values()];
}

/** Groups positions of the body into the lines that hold them. */
export function matchLines(body: string, spans: [number, number][], max = 50): { matches: NoteMatch[]; total: number } {
  const matches: NoteMatch[] = [];
  let line = 1;
  let start = 0;
  for (const [from, to] of spans.toSorted((a, b) => a[0] - b[0])) {
    for (let next = body.indexOf("\n", start); next >= 0 && next < from; next = body.indexOf("\n", start)) {
      line++;
      start = next + 1;
    }
    const newline = body.indexOf("\n", start);
    const text = body.slice(start, newline < 0 ? undefined : newline);
    const range: [number, number] = [from - start, Math.min(text.length, to - start)];
    const last = matches.at(-1);
    if (last?.line === line) {
      if (range[0] >= last.ranges.at(-1)![1]) last.ranges.push(range);
    } else matches.push({ line, text, ranges: [range] });
  }
  return { matches: matches.slice(0, max), total: spans.length };
}

const fold = (s: string) => s.toLowerCase();
export const escapeRegex = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

export interface Searchable {
  path: string;
  body: string;
  parsed: Parsed;
}
/** `null` when it does not match; otherwise what to highlight. */
type Term = (note: Searchable) => [number, number][] | null;

const every = (terms: Term[]): Term => (note) => {
  const spans: [number, number][] = [];
  for (const term of terms) {
    const found = term(note);
    if (!found) return null;
    spans.push(...found);
  }
  return spans;
};
const some = (terms: Term[]): Term => (note) => {
  const found = terms.map((t) => t(note)).filter((s) => s !== null);
  return found.length ? found.flat() : null;
};
const spansOf = (body: string, regex: RegExp): [number, number][] => [...body.matchAll(regex)].filter((m) => m[0]).map((m) => [m.index, m.index + m[0].length]);

/** Subset of Obsidian's search. Throws a string that explains the error. */
export function parseSearch(query: string): Term {
  const tokens = query.match(/-?(?:[\w-]+:)?(?:"[^"]*"?|\/(?:\\.|[^/\\])+\/|\[[^\]]*\]|\()|\)|[^\s()]+/g) ?? [];
  let at = 0;
  const group = (depth: number): Term => {
    const options: Term[][] = [[]];
    while (at < tokens.length) {
      const token = tokens[at++];
      if (token === ")") {
        if (!depth) throw new Error("unbalanced parentheses");
        return some(options.map(every));
      }
      if (token === "OR") options.push([]);
      else options.at(-1)!.push(term(token, depth));
    }
    if (depth) throw new Error("unbalanced parentheses");
    return some(options.filter((o, i) => o.length || !i).map(every));
  };
  const term = (token: string, depth: number): Term => {
    if (token.length > 1 && token.startsWith("-")) {
      const inner = term(token.slice(1), depth);
      return (note) => (inner(note) ? null : []);
    }
    if (token.endsWith("(")) return group(depth + 1);
    const property = /^\[([^\]:]+)(?::([^\]]*))?\]$/.exec(token);
    if (property) {
      const [, name, value] = property;
      return ({ parsed }) => {
        const key = Object.keys(parsed.props).find((k) => fold(k) === fold(name.trim()));
        if (!key) return null;
        return value === undefined || fold(JSON.stringify(parsed.props[key]) ?? "").includes(fold(value.trim().replace(/^"|"$/g, ""))) ? [] : null;
      };
    }
    const operator = /^(tag|path|file|content|line|section|block|match-case|ignore-case|task|task-todo|task-done):(.*)$/s.exec(token);
    const text = (operator ? operator[2] : token).replace(/^"|"$/g, "");
    if (operator?.[1] === "tag") {
      const tag = fold(text.replace(/^#/, ""));
      return ({ body, parsed }) => (parsed.tags.some((t) => fold(t) === tag || fold(t).startsWith(`${tag}/`)) ? spansOf(body, new RegExp(`#${escapeRegex(tag)}`, "gi")) : null);
    }
    if (operator?.[1] === "path") return ({ path }) => (fold(path).includes(fold(text)) ? [] : null);
    if (operator?.[1] === "file") return ({ path }) => (fold(path.slice(path.lastIndexOf("/") + 1)).includes(fold(text)) ? [] : null);
    if (operator?.[1]?.startsWith("task")) {
      const mark = { "task-todo": " ", "task-done": "x" }[operator[1]] ?? ".";
      const task = new RegExp(`(?<=^\\s*(?:[-*+]|\\d+\\.) \\[${mark}\\] .*)${text ? escapeRegex(text) : "\\S+"}`, "gim");
      return ({ body }) => {
        const spans = spansOf(body, task);
        return spans.length ? spans : null;
      };
    }
    const regex = /^\/(.+)\/$/s.exec(text);
    const pattern = new RegExp(regex ? regex[1] : escapeRegex(text), operator?.[1] === "match-case" ? "g" : "gi");
    return ({ path, body }) => {
      const spans = spansOf(body, pattern);
      return spans.length || (!operator && !regex && fold(path.slice(path.lastIndexOf("/") + 1)).includes(fold(text))) ? spans : null;
    };
  };
  return group(0);
}
