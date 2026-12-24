/** Variables and properties of templates, as in Obsidian. */
import { isScalar, isSeq, type Pair } from "yaml";
import { formatMoment } from "./dates";
import { addRaw, checked, eolOf, nameOf, pairOf, pairsOf, parseMap, putRaw, rawPair, rawValue, rootOf, setItems, type Item } from "./yaml";

export interface TemplateContext {
  title: string;
  date: Date;
  locale?: string;
}

/** `{{title}}`, `{{date}}` and `{{time}}`, the last two with an optional `:FORMAT`. Anything else stays as it is. */
export const fillTemplate = (text: string, { title, date, locale }: TemplateContext) =>
  text.replace(/\{\{\s*(title|date|time)\s*(?::([^}]*))?\}\}/gi, (_, name: string, format: string | undefined) => {
    const kind = name.toLowerCase();
    if (kind === "title") return title;
    return formatMoment(date, format?.trim() || (kind === "date" ? "YYYY-MM-DD" : "HH:mm"), locale);
  });

export function splitProperties(text: string): { yaml: string | null; content: string } {
  const m = /^\uFEFF?---[ \t]*\r?\n(?:([\s\S]*?)\r?\n)?---[ \t]*(?:\r?\n|$)/.exec(text);
  return m ? { yaml: m[1] ?? "", content: text.slice(m[0].length) } : { yaml: null, content: text };
}

const isEmpty = (v: unknown) => v === null || v === undefined || (isScalar(v) && (v.value === null || v.value === ""));
const keyOf = (node: unknown) => (isScalar(node) ? (node.source ?? String(node.value)) : JSON.stringify(node));

/**
 * Adds the properties the note lacks and joins the lists; the values of the note win. Everything is
 * copied as it is written, and what cannot be joined safely stays as it was.
 */
export function mergeProperties(note: string, template: string): string {
  const from = splitProperties(template).yaml;
  if (!from?.trim()) return note;
  const eol = eolOf(note);
  const to = splitProperties(note);
  if (!to.yaml?.trim()) return `${note.startsWith("\uFEFF") ? "\uFEFF" : ""}---${eol}${from.replace(/\r?\n/g, eol)}${eol}---${eol}${to.content.replace(/^\uFEFF/, "")}`;
  const source = parseMap(from);
  const root = source && rootOf(source);
  // `{a: 1}` has no lines to copy.
  if (!root || root.flow) return note;
  let yaml = to.yaml;
  for (const pair of pairsOf(root)) if (isScalar(pair.key)) yaml = checked(yaml, nameOf(pair), (doc) => mergePair(yaml, rootOf(doc), from, pair, eol)) ?? yaml;
  if (yaml === to.yaml) return note;
  const start = /^\uFEFF?---[ \t]*\r?\n/.exec(note)![0].length;
  return note.slice(0, start) + yaml.replace(/\r?\n$/, "") + note.slice(start + to.yaml.length);
}
function mergePair(yaml: string, map: ReturnType<typeof rootOf>, from: string, pair: Pair, eol: string): string {
  if (map?.flow) return yaml;
  const own = pairOf(map, nameOf(pair));
  if (!own) return addRaw(yaml, map, rawPair(from, pair), eol);
  if (isEmpty(own.value)) return isEmpty(pair.value) ? yaml : putRaw(yaml, own, rawValue(from, pair), eol);
  if (!isSeq(own.value) || !isSeq(pair.value)) return yaml;
  const known = new Set(own.value.items.map(keyOf));
  const items: Item[] = own.value.items.map((_, keep) => ({ keep }));
  for (const item of pair.value.items) {
    if (known.has(keyOf(item))) continue;
    // A text of several lines depends on its indentation: it is written again.
    const raw = isScalar(item) && item.range ? from.slice(item.range[0], item.range[1]) : "";
    items.push(raw && !raw.includes("\n") ? { raw } : { value: isScalar(item) ? item.value : (item as { toJSON(): unknown }).toJSON() });
  }
  return setItems(yaml, map!, own, items, { eol, step: 2, tight: false });
}
