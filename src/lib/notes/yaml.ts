/**
 * Edits of YAML that only touch the text of what changes. Writing a parsed document again turns
 * `01310` into `1310` and rounds long numbers, so nothing here ever does that: the parser only says
 * where things are. Functions return `null` when the edit cannot be made safely.
 */
import { isAlias, isCollection, isMap, isScalar, isSeq, parseDocument, stringify, type Document, type Pair, type YAMLMap, type YAMLSeq } from "yaml";

export type SimpleValue = string | number | boolean | null;
/** An item of a list: one that stays, as it is written; new text; or a new value. */
export type Item = { keep: number } | { raw: string } | { value: unknown };
export interface Style {
  eol: string;
  /** Spaces of each level. */
  step: number;
  /** Lists at the column of their key. */
  tight: boolean;
}
const STYLE: Style = { eol: "\n", step: 2, tight: false };
export const eolOf = (text: string) => (text.includes("\r\n") ? "\r\n" : "\n");

/** `null` when the text is not valid or is not a list of names and values. */
export function parseMap(text: string): Document | null {
  try {
    const doc = parseDocument(text, { keepSourceTokens: true });
    return doc.errors.length || (doc.contents !== null && !isMap(doc.contents)) ? null : doc;
  } catch {
    return null;
  }
}
export const rootOf = (doc: Document) => (isMap(doc.contents) ? doc.contents : null);
export const pairsOf = (map: YAMLMap | null) => map?.items ?? [];
/** Names as they are written: `007` is not `7`. */
export const nameOf = (p: Pair) => (isScalar(p.key) ? (p.key.source ?? String(p.key.value)) : "");
export const pairOf = (map: YAMLMap | null, name: string) => pairsOf(map).find((p) => isScalar(p.key) && nameOf(p) === name);

// Writing

/** One line. What other YAML readers take for something else goes between quotes. */
export function writeScalar(value: SimpleValue): string {
  if (value === null) return "";
  if (typeof value === "string" && (/[\r\n]/.test(value) || /^(y|n|yes|no|on|off)$/i.test(value))) return JSON.stringify(value);
  return stringify(value, { lineWidth: 0 }).trimEnd();
}
const isSimple = (v: unknown) => v === null || typeof v !== "object";
const pad = (text: string, by: number) => text.replace(/^(?=[^\n])/gm, " ".repeat(by));
const writeFlow = (v: unknown) => {
  const plain = isSimple(v) && v !== null ? writeScalar(v as SimpleValue) : "";
  return plain && !/^[^"'].*[,[\]{}]|^[[\]{},]/.test(plain) ? plain : JSON.stringify(v);
};
/** What goes after the colon; from the second line on, the lines below the key. */
function write(value: unknown, column: number, { step, tight }: Style): string {
  if (isSimple(value)) return writeScalar(value as SimpleValue);
  const list = Array.isArray(value);
  if (!Object.keys(value as object).length) return list ? "[]" : "{}";
  const text = list && value.every(isSimple) ? value.map((v) => `- ${writeScalar(v as SimpleValue)}`).join("\n") : stringify(value, { lineWidth: 0, indent: step, indentSeq: !tight }).trimEnd();
  return `\n${pad(text, list && tight ? column : column + step)}`;
}

// Places in the text

const lineStart = (t: string, at: number) => (at ? t.lastIndexOf("\n", at - 1) + 1 : 0);
/** After the line break. A block of text already ends there. */
function lineEnd(t: string, at: number): number {
  if (at && t[at - 1] === "\n") return at;
  const i = t.indexOf("\n", at);
  return i < 0 ? t.length : i + 1;
}
const rangeOf = (node: unknown): [number, number] => {
  const range = (node as { range?: [number, number, number] | null } | null)?.range;
  if (!range) throw new Error("no position");
  return [range[0], range[1]];
};
const isEmpty = (v: unknown) => !v || (isScalar(v) && v.value === null && !v.source);
const isBlock = (v: unknown): v is YAMLMap | YAMLSeq => isCollection(v) && !v.flow;
function colonEnd(p: Pair): number {
  const colon = p.srcToken?.sep?.find((s) => s.type === "map-value-ind");
  if (!colon) throw new Error("no colon");
  return colon.offset + 1;
}
const pairStart = (p: Pair) => p.srcToken?.start.find((s) => s.type === "anchor" || s.type === "tag" || s.type === "explicit-key-ind")?.offset ?? rangeOf(p.key)[0];
const pairEnd = (p: Pair): number => (!isEmpty(p.value) ? endOf(p.value) : p.srcToken?.sep?.some((s) => s.type === "map-value-ind") ? colonEnd(p) : rangeOf(p.key)[1]);
function endOf(node: unknown): number {
  if (isBlock(node) && node.items.length) return isMap(node) ? pairEnd(node.items.at(-1) as Pair) : endOf(node.items.at(-1));
  return rangeOf(node)[1];
}
const closed = (t: string, eol: string) => (t && !t.endsWith("\n") ? t + eol : t);

/** The text after the colon and the lines that belong to it, with the comments beside them. */
export function rawValue(t: string, p: Pair): string {
  return t.slice(colonEnd(p), lineEnd(t, pairEnd(p))).replace(/^[ \t]+/, "").trimEnd().replaceAll("\r\n", "\n");
}
export const rawPair = (t: string, p: Pair) => t.slice(lineStart(t, pairStart(p)), lineEnd(t, pairEnd(p))).trimEnd().replaceAll("\r\n", "\n");

// Edits. Positions are of `t`, so each one needs a new parse after it.

/** `raw` as in `write`. A comment on the line of the key stays there. */
export function putRaw(t: string, p: Pair, raw: string, eol: string): string {
  const [first, ...rest] = raw.split("\n");
  const old = p.value;
  let [from, to] = isBlock(old) || isEmpty(old) ? [colonEnd(p), colonEnd(p)] : rangeOf(old);
  let after = t.slice(to);
  if (isBlock(old)) after = t.slice(to, lineEnd(t, to)) + t.slice(lineEnd(t, endOf(old)));
  // A block of text (`|`) ends with the line itself.
  else after = (/\r?\n$/.exec(t.slice(from, to))?.[0] ?? "") + after;
  if (!first) while (t[from - 1] === " ") from--;
  const head = t.slice(0, from) + (first && t[from - 1] === ":" ? " " : "") + first;
  if (!rest.length) return head + after;
  const out = closed(head + after, eol);
  to = lineEnd(out, head.length);
  return out.slice(0, to) + rest.join(eol) + eol + out.slice(to);
}
/** Adds a pair at the end, or at the start. Without a map, at the end of the text. */
export function addRaw(t: string, map: YAMLMap | null, text: string, eol: string, first = false): string {
  const out = closed(t, eol);
  const pairs = pairsOf(map);
  const column = pairs.length ? columnOf(t, map!) : 0;
  const lines = pad(text, column).replaceAll("\n", eol) + eol;
  if (!pairs.length) return out + lines;
  let at = first ? lineStart(t, pairStart(pairs[0])) : lineEnd(out, pairEnd(pairs.at(-1)!));
  // The comments right above the first name are about it.
  while (first && at && /^[ \t]*#/.test(out.slice(lineStart(out, at - 1), at))) at = lineStart(out, at - 1);
  return out.slice(0, at) + lines + out.slice(at);
}
const columnOf = (t: string, map: YAMLMap) => {
  const at = pairStart(pairsOf(map)[0]);
  return at - lineStart(t, at);
};
/** Sets the value of a name, which may not exist yet. */
export function setIn(t: string, map: YAMLMap | null, name: string, value: unknown, style: Style, first = false): string {
  const p = pairOf(map, name);
  if (map?.flow && map.items.length) {
    if (!p) {
      const at = pairEnd(pairsOf(map).at(-1)!);
      return `${t.slice(0, at)}, ${writeFlow(name)}: ${writeFlow(value)}${t.slice(at)}`;
    }
    return putRaw(t, p, writeFlow(value), style.eol);
  }
  if (p) return putRaw(t, p, write(value, columnOf(t, map!), style), style.eol);
  // `{}`: the names go below, one on each line.
  const [from, to] = map?.flow ? rangeOf(map) : [0, 0];
  const raw = write(value, 0, style);
  return addRaw(t.slice(0, from) + t.slice(to).replace(from === to ? /$^/ : /^[ \t]*\r?\n/, ""), map?.flow ? null : map, `${writeScalar(name)}:${raw && !raw.startsWith("\n") ? " " : ""}${raw}`, style.eol, first);
}
export function removeIn(t: string, map: YAMLMap, p: Pair): string {
  const pairs = pairsOf(map);
  const i = pairs.indexOf(p);
  const [start, end] = [pairStart(p), pairEnd(p)];
  const next = pairs.at(i + 1);
  if (map.flow) {
    if (i + 1 < pairs.length) return t.slice(0, start) + t.slice(pairStart(next!));
    return t.slice(0, i ? pairEnd(pairs[i - 1]) : start) + t.slice(end);
  }
  const line = lineStart(t, start);
  if (!t.slice(line, start).trim()) return t.slice(0, line) + t.slice(lineEnd(t, end));
  // The first of an item of a list shares its line with the dash.
  return i + 1 < pairs.length ? t.slice(0, start) + t.slice(pairStart(next!)) : `${t.slice(0, start)}{}${t.slice(end)}`;
}
export function renameIn(t: string, map: YAMLMap, p: Pair, name: string): string {
  const [from, to] = rangeOf(p.key);
  return t.slice(0, from) + (map.flow ? JSON.stringify(name) : writeScalar(name)) + t.slice(to);
}
/** Changes the list a pair has. Items that stay keep their lines, with the comments above them. */
export function setItems(t: string, map: YAMLMap, p: Pair, items: readonly Item[], style: Style): string {
  const seq = p.value as YAMLSeq;
  const old = seq.items;
  const stays = (x: Item | undefined, i: number) => !!x && "keep" in x && x.keep === i;
  if (items.length === old.length && items.every(stays)) return t;
  if (!items.length) return putRaw(t, p, "[]", style.eol);
  if (seq.flow) {
    if (!old.length && items.every((x) => "value" in x)) return putRaw(t, p, map.flow ? `[${items.map((x) => writeFlow(x.value)).join(", ")}]` : write(items.map((x) => x.value), columnOf(t, map), style), style.eol);
    const text = (x: Item) => ("keep" in x ? t.slice(rangeOf(old[x.keep])[0], endOf(old[x.keep])) : "value" in x ? writeFlow(x.value) : /^[^"'].*[,[\]{}]/.test(x.raw) ? JSON.stringify(x.raw) : x.raw);
    if (old.length && old.every((_, i) => stays(items[i], i))) {
      const at = endOf(old.at(-1));
      return `${t.slice(0, at)}, ${items.slice(old.length).map(text).join(", ")}${t.slice(at)}`;
    }
    const [from, to] = rangeOf(seq);
    return `${t.slice(0, from)}[${items.map(text).join(", ")}]${t.slice(to)}`;
  }
  const whole = closed(t, style.eol);
  const start = lineEnd(whole, colonEnd(p));
  let at = start;
  const lines = old.map((node) => {
    const from = at;
    at = lineEnd(whole, endOf(node));
    return whole.slice(from, at);
  });
  const indent = /^([ \t]*)-/m.exec(lines[0])?.[1] ?? "";
  const added = (x: Exclude<Item, { keep: number }>) => {
    const text = "raw" in x ? x.raw : isSimple(x.value) ? writeScalar(x.value as SimpleValue) : stringify(x.value, { lineWidth: 0, indent: style.step, indentSeq: !style.tight }).trimEnd();
    return `${indent}- ${text.replaceAll("\n", `${style.eol}${indent}  `)}${style.eol}`;
  };
  return whole.slice(0, start) + items.map((x) => ("keep" in x ? lines[x.keep] : added(x))).join("") + whole.slice(at);
}

// Names at the top level, checked

/** Makes an edit and only accepts it if every other name still has its value. */
export function checked(t: string, name: string, edit: (doc: Document) => string, renamed = name): string | null {
  const before = parseMap(t);
  if (!before) return null;
  try {
    const out = edit(before);
    const after = parseMap(out);
    if (!after) return null;
    const values = (doc: Document, skip: string): unknown[] => pairsOf(rootOf(doc)).filter((p) => nameOf(p) !== skip).map((p) => [nameOf(p), isScalar(p.value) || isCollection(p.value) || isAlias(p.value) ? (p.value.toJS(doc) as unknown) : null]);
    return JSON.stringify(values(before, name)) === JSON.stringify(values(after, renamed)) ? out : null;
  } catch {
    // No position for something, or aliases that expand without end.
    return null;
  }
}
export const setValue = (t: string, name: string, value: SimpleValue | readonly string[], eol = eolOf(t)) =>
  checked(t, name, (doc) => {
    const map = rootOf(doc);
    const p = pairOf(map, name);
    const style = { ...STYLE, eol };
    if (!Array.isArray(value) || !p || !isSeq(p.value)) return setIn(t, map, name, value, style);
    const left = p.value.items.map((node, i) => ({ i, text: isScalar(node) ? (node.source ?? String(node.value)) : null }));
    const items = (value as readonly string[]).map((v): Item => {
      const at = left.findIndex((x) => x.text === v);
      return at < 0 ? { value: v } : { keep: left.splice(at, 1)[0].i };
    });
    return setItems(t, map!, p, items, style);
  });
export const renameKey = (t: string, name: string, to: string) => checked(t, name, (doc) => renameIn(t, rootOf(doc)!, pairOf(rootOf(doc), name)!, to), to);
export const removeKey = (t: string, name: string) => checked(t, name, (doc) => removeIn(t, rootOf(doc)!, pairOf(rootOf(doc), name)!));
