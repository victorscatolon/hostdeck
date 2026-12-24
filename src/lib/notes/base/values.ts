import type { BaseColumn } from "@/ipc/bindings/BaseColumn";
import type { BaseRow } from "@/ipc/bindings/BaseRow";
import type { BaseValue } from "@/ipc/bindings/BaseValue";
import { i18n } from "@/i18n";
import { splitTarget, targetLabel } from "@/lib/notes/markdown/links";

/** `[[target|alias]]`, also with the `!` of an embed. */
export function parseLink(text: string): { target: string; label: string } | null {
  const m = /^!?\[\[([^\]|]+)(?:\|([^\]]*))?\]\]$/.exec(text.trim());
  return m ? { target: m[1].trim(), label: m[2]?.trim() || targetLabel(m[1]) } : null;
}
/** Day in local time: `new Date("2026-01-02")` would be the day before in half the world. */
function parseDate(iso: string): { date: Date; time: boolean } | null {
  const m = /^(\d{4})-(\d\d)-(\d\d)(?:[T ](.+))?$/.exec(iso);
  if (!m) return null;
  const date = m[4] ? new Date(iso.replace(" ", "T")) : new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
  return Number.isNaN(date.getTime()) ? null : { date, time: !!m[4] };
}
export function formatIso(iso: string): string {
  const d = parseDate(iso);
  if (!d) return iso;
  const day = { year: "numeric", month: "2-digit", day: "2-digit" } as const;
  return d.date.toLocaleString(i18n.global.locale.value, d.time ? { ...day, hour: "2-digit", minute: "2-digit" } : day);
}
export function valueText(v: BaseValue): string {
  switch (v.type) {
    case "null": return "";
    case "bool": return String(v.value);
    case "number": return String(v.value);
    case "date": return formatIso(v.value);
    case "link": return parseLink(v.value)?.label ?? v.value;
    case "list": return v.value.map(valueText).join(", ");
    default: return v.value;
  }
}

const isBlank = (v: BaseValue) => v.type === "null" || v.type === "error";
let collator: { locale: string; compare: (a: string, b: string) => number } | undefined;
export function compareValues(a: BaseValue, b: BaseValue): number {
  if (a.type === "number" && b.type === "number") return a.value - b.value;
  if (a.type === "bool" && b.type === "bool") return Number(a.value) - Number(b.value);
  if (a.type === "date" && b.type === "date") return (parseDate(a.value)?.date.getTime() ?? 0) - (parseDate(b.value)?.date.getTime() ?? 0);
  const locale = i18n.global.locale.value;
  if (collator?.locale !== locale) collator = { locale, compare: new Intl.Collator(locale, { numeric: true, sensitivity: "base" }).compare };
  return collator.compare(valueText(a), valueText(b));
}
export interface SessionSort {
  column: string;
  desc: boolean;
}
/** Order chosen on the header, only for this view. Empty values go last either way. */
export function sortRows(rows: BaseRow[], columns: BaseColumn[], sort: SessionSort | null): BaseRow[] {
  const at = sort ? columns.findIndex((c) => c.id === sort.column) : -1;
  if (!sort || at < 0) return rows;
  return [...rows].sort((x, y) => {
    const [a, b] = [x.values[at], y.values[at]];
    if (isBlank(a) || isBlank(b)) return Number(isBlank(a)) - Number(isBlank(b));
    return compareValues(a, b) * (sort.desc ? -1 : 1);
  });
}

export type CellKind = "text" | "number" | "checkbox" | "date" | "datetime";
/** How a cell is edited; `null` if it cannot be. Only properties of Markdown notes are. */
export function cellKind(row: BaseRow, columnId: string, value: BaseValue, declared: string | undefined, sample: BaseValue | undefined): CellKind | null {
  if (row.item.type !== "note" || !columnId.startsWith("note.") || /\.(canvas|base)$/i.test(row.path)) return null;
  switch (value.type) {
    case "bool": return "checkbox";
    case "number": return "number";
    case "date": return value.value.length > 10 ? "datetime" : "date";
    case "text": case "link": return "text";
    case "null": break;
    default: return null;
  }
  // Empty: what was declared or, without it, what the other rows have.
  if (declared === "text" || declared === "number" || declared === "checkbox" || declared === "date" || declared === "datetime") return declared;
  if (declared || sample?.type === "list") return null;
  return sample && sample.type !== "null" ? cellKind(row, columnId, sample, undefined, undefined) : "text";
}

/** Attachment of a card's cover, a colour, or nothing. Addresses of the web are never loaded. */
export function parseCover(cover: string): { type: "file"; target: string } | { type: "color"; color: string } | { type: "remote" } {
  const text = cover.trim();
  if (/^#([0-9a-f]{3}|[0-9a-f]{6})$/i.test(text)) return { type: "color", color: text };
  if (/^([a-z][a-z0-9+.-]*:|[\\/]{2})/i.test(text)) return { type: "remote" };
  return { type: "file", target: splitTarget(parseLink(text)?.target ?? text).path };
}
