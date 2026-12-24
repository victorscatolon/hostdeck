/** Dados da grade: valores sempre em texto exato, ordenação e filtro sobre as linhas já carregadas. */
import type { CellKind } from "@/ipc/bindings/CellKind";
import { compareNumKeys, compareNumText, parseNum, type NumKey } from "../decimal";
import { includes } from "../fuzzy";

export type Cell = string | null;
export type Row = Cell[];
export interface SortSpec {
  column: number;
  desc: boolean;
}
export type FilterOp = "contains" | "equals" | "notEquals" | "less" | "greater" | "isNull" | "notNull";
export const FILTER_OPS: FilterOp[] = ["contains", "equals", "notEquals", "less", "greater", "isNull", "notNull"];
export interface FilterSpec {
  /** -1 procura em todas as colunas. */
  column: number;
  op: FilterOp;
  value: string;
}

export const isNumeric = (k: CellKind) => k === "integer" || k === "decimal" || k === "float";

/** Índices das linhas na ordem de exibição; `null` = ordem original, sem alocar. */
export function buildView(rows: Row[], kinds: CellKind[], sort: SortSpec | null, filter: FilterSpec | null): Uint32Array | null {
  const match = filter && matcher(kinds, filter);
  if (!sort && !match) return null;
  let index = new Uint32Array(rows.length);
  let n = 0;
  for (let i = 0; i < rows.length; i++) if (!match || match(rows[i])) index[n++] = i;
  index = index.slice(0, n);
  if (!sort) return index;

  const { column, desc } = sort;
  const sign = desc ? -1 : 1;
  let compare: (a: number, b: number) => number;
  if (isNumeric(kinds[column])) {
    // Chaves prontas de uma vez: analisar o texto a cada comparação seria muito mais lento.
    const keys = rows.map((r) => (r[column] === null ? null : parseNum(r[column])));
    compare = (a, b) => nullsLast(keys[a], keys[b], sign, (x: NumKey, y: NumKey) => compareNumKeys(x, y));
  } else {
    const keys = rows.map((r) => r[column]?.toLowerCase() ?? null);
    compare = (a, b) => nullsLast(keys[a], keys[b], sign, (x: string, y: string) => (x < y ? -1 : x > y ? 1 : 0));
  }
  // Empate mantém a ordem do servidor.
  return index.sort((a, b) => compare(a, b) || a - b);
}

function nullsLast<T>(a: T | null, b: T | null, sign: number, compare: (a: T, b: T) => number): number {
  if (a === null || b === null) return a === b ? 0 : a === null ? 1 : -1;
  return sign * compare(a, b);
}

function matcher(kinds: CellKind[], f: FilterSpec): ((row: Row) => boolean) | null {
  const needsValue = f.op !== "isNull" && f.op !== "notNull";
  if (needsValue && f.value === "") return null;
  const test = (cell: Cell, kind: CellKind): boolean => {
    if (f.op === "isNull") return cell === null;
    if (f.op === "notNull") return cell !== null;
    if (cell === null) return f.op === "notEquals";
    if (f.op === "contains") return includes(cell, f.value);
    const order = isNumeric(kind) ? compareNumText(cell, f.value.trim()) : cell < f.value ? -1 : cell > f.value ? 1 : 0;
    return f.op === "equals" ? order === 0 : f.op === "notEquals" ? order !== 0 : f.op === "less" ? order < 0 : order > 0;
  };
  const { column } = f;
  if (column >= 0) return (row) => test(row[column], kinds[column]);
  return f.op === "notEquals" || f.op === "notNull"
    ? (row) => row.every((c, i) => test(c, kinds[i]))
    : (row) => row.some((c, i) => test(c, kinds[i]));
}

const JSON_NUMBER = /^-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?$/;

export function toTsv(rows: Row[], header?: string[]): string {
  const clean = (c: Cell) => (c === null ? "" : /[\t\n\r"]/.test(c) ? `"${c.replaceAll('"', '""')}"` : c);
  return [...(header ? [header.map(clean)] : []), ...rows.map((r) => r.map(clean))].map((r) => r.join("\t")).join("\n");
}
/** Números entram com os dígitos originais: o JSON não limita a precisão, só o `JSON.parse`. */
export function toJsonText(rows: Row[], names: string[], kinds: CellKind[]): string {
  const cell = (c: Cell, k: CellKind) =>
    c === null ? "null" : isNumeric(k) && JSON_NUMBER.test(c) ? c : k === "boolean" && (c === "true" || c === "false") ? c : JSON.stringify(c);
  const lines = rows.map((r) => `  {${r.map((c, i) => `${JSON.stringify(names[i])}: ${cell(c, kinds[i])}`).join(", ")}}`);
  return `[\n${lines.join(",\n")}\n]`;
}
