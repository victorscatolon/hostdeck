/** Variables and properties of templates, as in Obsidian. */
import { isMap, isScalar, isSeq, parseDocument, type Document } from "yaml";
import { formatMoment } from "./dates";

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
  const m = /^---[ \t]*\r?\n(?:([\s\S]*?)\r?\n)?---[ \t]*(?:\r?\n|$)/.exec(text);
  return m ? { yaml: m[1] ?? "", content: text.slice(m[0].length) } : { yaml: null, content: text };
}

const parse = (yaml: string): Document | null => {
  const doc = parseDocument(yaml);
  return doc.errors.length || (doc.contents !== null && !isMap(doc.contents)) ? null : doc;
};
const isEmpty = (v: unknown) => v === null || v === undefined || (isScalar(v) && (v.value === null || v.value === ""));

/** Adds the properties the note lacks and joins the lists; the values of the note win. */
export function mergeProperties(note: string, template: string): string {
  const from = splitProperties(template);
  if (!from.yaml?.trim()) return note;
  const to = splitProperties(note);
  if (!to.yaml?.trim()) return `---\n${from.yaml}\n---\n${to.content}`;
  const target = parse(to.yaml);
  const source = parse(from.yaml);
  if (!target || !source || !isMap(source.contents)) return note;
  for (const { key, value } of source.contents.items) {
    const name = isScalar(key) ? key.value : key;
    const own = target.get(name, true);
    if (isEmpty(own)) target.set(name, value);
    else if (isSeq(own) && isSeq(value)) {
      const known = new Set(own.items.map((x) => JSON.stringify(x)));
      for (const item of value.items) if (!known.has(JSON.stringify(item))) own.add(item);
    }
  }
  return `---\n${target.toString({ lineWidth: 0 }).trimEnd()}\n---\n${to.content}`;
}
