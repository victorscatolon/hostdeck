/** Enough of Bases for the interface: simple comparisons, sorting, groups and summaries. */
import type { BaseResult } from "@/ipc/bindings/BaseResult";
import type { BaseRow } from "@/ipc/bindings/BaseRow";
import type { BaseValue } from "@/ipc/bindings/BaseValue";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import { yaml } from "./text";

export interface BaseItem {
  item: NoteItemRef;
  /** `name`, `path`, `folder`, `ext`, `size`, `ctime`, `mtime`, `tags`, `links`, `aliases`. */
  file: Record<string, unknown>;
  props: Record<string, unknown>;
}
type Filter = string | { and?: Filter[]; or?: Filter[]; not?: Filter[] };
interface View {
  type?: string;
  name?: string;
  filters?: Filter;
  order?: string[];
  sort?: { property: string; direction?: string }[];
  groupBy?: string | { property: string; direction?: string };
  image?: string;
  limit?: number;
  summaries?: Record<string, string>;
}
interface Source {
  filters?: Filter;
  formulas?: Record<string, string>;
  properties?: Record<string, { displayName?: string }>;
  views?: View[];
}

const columnId = (id: string) => (/^(note|file|formula)\./.test(id) ? id : `note.${id}`);

const text = (v: unknown): string => (Array.isArray(v) ? v.map(text).join(", ") : v === null || v === undefined ? "" : typeof v === "string" ? v : typeof v === "number" || typeof v === "boolean" ? String(v) : JSON.stringify(v));

function toValue(v: unknown): BaseValue {
  if (v === null || v === undefined || v === "") return { type: "null" };
  if (typeof v === "boolean") return { type: "bool", value: v };
  if (typeof v === "number") return { type: "number", value: v };
  if (Array.isArray(v)) return { type: "list", value: v.map(toValue) };
  const s = text(v);
  if (/^\[\[[^\]]+\]\]$/.test(s)) return { type: "link", value: s };
  if (/^\d{4}-\d\d-\d\d(T[\d:.]+(Z|[+-]\d\d:\d\d)?)?$/.test(s)) return { type: "date", value: s };
  return { type: "text", value: s };
}

export function queryBase(source: string, viewName: string | null, context: BaseItem | null, items: BaseItem[]): BaseResult {
  const base = (yaml(source) ?? {}) as Source;
  if (typeof base !== "object" || Array.isArray(base)) throw new Error("not a base");
  const warnings = new Set<string>();
  const views = base.views?.length ? base.views : [{ type: "table", name: "Table" }];
  const found = viewName === null ? 0 : views.findIndex((v) => v.name === viewName);
  if (found < 0) warnings.add(`Unknown view: ${viewName}`);
  const index = Math.max(0, found);
  const view: View = views[index];

  const read = (item: BaseItem, expr: string): unknown => {
    const e = expr.trim();
    if (/^(["']).*\1$/s.test(e)) return e.slice(1, -1);
    if (/^-?\d+(\.\d+)?$/.test(e)) return Number(e);
    if (e === "true" || e === "false") return e === "true";
    if (e === "null") return null;
    if (e === "this" || e.startsWith("this.")) return context ? read(context, e.slice(5) || "file.path") : null;
    if (e === "file") return item.file.path;
    if (e.startsWith("file.")) return item.file[e.slice(5)];
    if (e.startsWith("formula.")) return calculate(item, base.formulas?.[e.slice(8)] ?? "null");
    return item.props[e.replace(/^note\./, "")];
  };
  const calculate = (item: BaseItem, expr: string): unknown => {
    const round = /^\((.+)\)\.round\((\d*)\)$/.exec(expr);
    if (round) {
      const value = calculate(item, round[1]);
      return typeof value === "number" ? Number(value.toFixed(Number(round[2]))) : null;
    }
    const math = /^(.+?)\s+([+*/-])\s+(.+)$/.exec(expr);
    if (!math) {
      if (!/^[\w.\-"' ]+$/.test(expr)) warnings.add(`Unsupported: ${expr}`);
      return read(item, expr);
    }
    const [a, b] = [read(item, math[1]), read(item, math[3])];
    if (math[2] === "+" && (typeof a === "string" || typeof b === "string")) return text(a) + text(b);
    if (typeof a !== "number" || typeof b !== "number") return null;
    return math[2] === "+" ? a + b : math[2] === "-" ? a - b : math[2] === "*" ? a * b : a / b;
  };
  const same = (a: unknown, b: unknown) => text(a).toLowerCase() === text(b).toLowerCase();
  const test = (item: BaseItem, expr: string): boolean => {
    const e = expr.trim();
    for (const [mark, join] of [["||", "some"], ["&&", "every"]] as const) if (e.includes(mark)) return e.split(mark)[join]((part) => test(item, part));
    if (e.startsWith("!") && !e.startsWith("!=")) return !test(item, e.slice(1));
    const call = /^([\w.]+)\.(hasTag|inFolder|hasLink|hasProperty|contains|isEmpty|startsWith)\((.*)\)$/.exec(e);
    if (call) {
      const args = call[3].split(",").filter((a) => a.trim()).map((a) => read(item, a));
      const own = read(item, call[1]);
      const list = (v: unknown) => (Array.isArray(v) ? v : []).map((x) => text(x).toLowerCase());
      switch (call[2]) {
        case "hasTag": return args.some((a) => list(item.file.tags).some((t) => t === text(a).toLowerCase() || t.startsWith(`${text(a).toLowerCase()}/`)));
        case "inFolder": return `${text(item.file.folder)}/`.startsWith(`${text(args[0])}/`);
        case "hasLink": return list(item.file.links).some((l) => l === text(args[0]).toLowerCase() || l.endsWith(`/${text(args[0]).toLowerCase()}`));
        case "hasProperty": return text(args[0]) in item.props;
        case "contains": return Array.isArray(own) ? own.some((x) => same(x, args[0])) : text(own).toLowerCase().includes(text(args[0]).toLowerCase());
        case "startsWith": return text(own).startsWith(text(args[0]));
        default: return text(own) === "";
      }
    }
    const compare = /^(.+?)\s*(==|!=|>=|<=|>|<)\s*(.+)$/.exec(e);
    if (compare) {
      const [a, b] = [read(item, compare[1]), read(item, compare[3])];
      if (compare[2] === "==") return same(a, b);
      if (compare[2] === "!=") return !same(a, b);
      if (a === null || a === undefined || b === null || b === undefined) return false;
      const order = compareValues(a, b);
      return compare[2] === ">" ? order > 0 : compare[2] === "<" ? order < 0 : compare[2] === ">=" ? order >= 0 : order <= 0;
    }
    if (/^[\w. -]+$/.test(e)) return Boolean(read(item, e));
    warnings.add(`Unsupported: ${e}`);
    return true;
  };
  const passes = (item: BaseItem, f: Filter | undefined): boolean => {
    if (!f) return true;
    if (typeof f === "string") return test(item, f);
    return (f.and ?? []).every((x) => passes(item, x)) && (!f.or?.length || f.or.some((x) => passes(item, x))) && !(f.not ?? []).some((x) => passes(item, x));
  };

  let rows = items.filter((i) => passes(i, base.filters) && passes(i, view.filters));
  for (const s of (view.sort ?? []).toReversed()) {
    const sign = s.direction?.toUpperCase() === "DESC" ? -1 : 1;
    const at = columnId(s.property);
    rows = rows.toSorted((a, b) => {
      const [x, y] = [read(a, at), read(b, at)];
      return x === y ? 0 : x === null || x === undefined ? 1 : y === null || y === undefined ? -1 : sign * compareValues(x, y);
    });
  }
  const total = rows.length;
  if (view.limit) rows = rows.slice(0, view.limit);
  const columns = (view.order ?? ["file.name"]).map((id) => {
    const full = columnId(id);
    const name = full.slice(full.indexOf(".") + 1);
    const labels = base.properties ?? {};
    const summary = view.summaries?.[id] ?? view.summaries?.[full];
    return { id: full, label: labels[full]?.displayName ?? labels[id]?.displayName ?? name, summary: summary ? summarize(summary, rows.map((r) => read(r, full))) : null };
  });
  const cover = view.image ? columnId(view.image) : null;
  const row = (r: BaseItem): BaseRow => ({ item: r.item, path: text(r.file.path), values: columns.map((c) => toValue(read(r, c.id))), cover: cover ? text(read(r, cover)) || null : null });
  const groupBy = typeof view.groupBy === "string" ? { property: view.groupBy } : view.groupBy;
  const groups = new Map<string, BaseItem[]>();
  if (groupBy) for (const r of rows) {
    const key = text(read(r, columnId(groupBy.property)));
    groups.set(key, [...(groups.get(key) ?? []), r]);
  }
  const keys = [...groups.keys()].toSorted((a, b) => (a === "" ? 1 : b === "" ? -1 : a.localeCompare(b)));
  if (groupBy?.direction?.toUpperCase() === "DESC") keys.reverse();
  return {
    views: views.map((v, i) => ({ name: v.name ?? `View ${i + 1}`, kind: v.type ?? "table" })),
    view: index,
    columns,
    groups: groupBy ? keys.map((k) => ({ key: toValue(read(groups.get(k)![0], columnId(groupBy.property))), rows: groups.get(k)!.map(row) })) : [{ key: null, rows: rows.map(row) }],
    total,
    warnings: [...warnings],
  };
}

const compareValues = (a: unknown, b: unknown) => (typeof a === "number" && typeof b === "number" ? a - b : text(a).localeCompare(text(b), undefined, { numeric: true }));

function summarize(name: string, values: unknown[]): string {
  const numbers = values.filter((v) => typeof v === "number");
  const filled = values.filter((v) => text(v) !== "");
  const format = (n: number) => (Number.isFinite(n) ? String(Math.round(n * 100) / 100) : "");
  const sum = numbers.reduce((a, b) => a + b, 0);
  switch (name.toLowerCase()) {
    case "sum": return format(sum);
    case "average": return format(sum / numbers.length);
    case "min": return format(Math.min(...numbers));
    case "max": return format(Math.max(...numbers));
    case "filled": return String(filled.length);
    case "empty": return String(values.length - filled.length);
    case "unique": return String(new Set(filled.map(text)).size);
    case "checked": return String(values.filter((v) => v === true).length);
    case "unchecked": return String(values.filter((v) => v === false).length);
    default: return "";
  }
}
