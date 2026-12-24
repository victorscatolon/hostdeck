/** Properties of a note, edited in the YAML itself so that comments and order stay. */
import { isAlias, isMap, isScalar, isSeq, type Document } from "yaml";
import { nameOf, pairOf, pairsOf, parseMap, removeKey, renameKey, rootOf, setValue } from "../yaml";

export const PROPERTY_KINDS = ["text", "list", "number", "checkbox", "date", "datetime", "tags"] as const;
export type PropertyKind = (typeof PROPERTY_KINDS)[number];
export type PropertyValue = string | number | boolean | null | string[];
export interface Property {
  name: string;
  kind: PropertyKind;
  value: PropertyValue;
  /** What is written, for a single value: `1.50` is not shown as `1.5`. */
  text: string;
  /** Nested data, which only the source can edit. */
  complex: boolean;
}

const DATE = /^\d{4}-\d{2}-\d{2}$/;
const DATETIME = /^\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}(:\d{2}(\.\d+)?)?$/;
const isKind = (k: string | undefined): k is PropertyKind => PROPERTY_KINDS.includes(k as PropertyKind);

/** YAML between the `---` lines. */
export const innerYaml = (source: string) => source.replace(/^\ufeff?---[ \t]*\n?/, "").replace(/(^|\n)---[ \t]*$/, "");
export const wrapYaml = (yaml: string) => `---\n${yaml}${yaml && !yaml.endsWith("\n") ? "\n" : ""}---`;

function guess(name: string, value: PropertyValue): PropertyKind {
  if (/^tags?$/i.test(name)) return "tags";
  if (/^(aliases|cssclasses)$/i.test(name) || Array.isArray(value)) return "list";
  if (typeof value === "boolean") return "checkbox";
  if (typeof value === "number") return "number";
  if (typeof value === "string" && DATE.test(value)) return "date";
  return typeof value === "string" && DATETIME.test(value) ? "datetime" : "text";
}
/** The declared type only counts while the value fits it: showing must never lose what is written. */
function fits(kind: PropertyKind, value: PropertyValue): boolean {
  if (value === null) return true;
  if (kind === "list" || kind === "tags") return Array.isArray(value) || typeof value === "string";
  if (Array.isArray(value)) return false;
  if (kind === "checkbox") return typeof value === "boolean";
  if (kind === "number") return typeof value === "number";
  if (kind === "date") return typeof value === "string" && DATE.test(value);
  if (kind === "datetime") return typeof value === "string" && DATETIME.test(value);
  return true;
}

/** Written like this, showing the number and writing it again gives the same number. */
const exact = (source: string) => /^-?(0|[1-9]\d*)(\.\d+)?$/.test(source) && source.replace(/\D/g, "").length <= 15;

export class Properties {
  private constructor(private doc: Document, private yaml: string) {}

  /** `null` when the YAML is not valid or is not a list of names and values. */
  static parse(yaml: string): Properties | null {
    const doc = parseMap(yaml);
    return doc && pairsOf(rootOf(doc)).every((p) => isScalar(p.key)) ? new Properties(doc, yaml) : null;
  }
  private apply(yaml: string | null): boolean {
    const doc = yaml === null ? null : parseMap(yaml);
    if (!doc) return false;
    [this.doc, this.yaml] = [doc, yaml!];
    return true;
  }
  private read(node: unknown): { value: PropertyValue; complex: boolean } {
    if (node === null || node === undefined) return { value: null, complex: false };
    if (isScalar(node)) {
      const { value, source } = node;
      if (value === null || typeof value === "boolean" || typeof value === "string") return { value, complex: false };
      // `007`, `+55`, `1e5` and numbers with too many digits are text to whoever wrote them.
      return { value: typeof value === "number" && source !== undefined && exact(source) ? value : (source ?? ""), complex: false };
    }
    if (isSeq(node) && node.items.every((i) => isScalar(i) && i.value !== null)) return { value: node.items.map((i) => (isScalar(i) ? (i.source ?? String(i.value)) : "")), complex: false };
    // `[[link]]` without quotes is a list inside a list.
    if (isSeq(node) || isMap(node) || isAlias(node)) return { value: JSON.stringify(node), complex: true };
    return { value: null, complex: true };
  }
  list(types: Readonly<Record<string, string | undefined>> = {}): Property[] {
    return pairsOf(rootOf(this.doc)).map((p) => {
      const name = nameOf(p);
      const { value, complex } = this.read(p.value);
      const declared = Object.hasOwn(types, name) ? types[name] : undefined;
      const kind = complex ? "text" : isKind(declared) && fits(declared, value) ? declared : guess(name, value);
      const text = isScalar(p.value) && typeof value === "number" ? (p.value.source ?? String(value)) : Array.isArray(value) || value === null ? "" : String(value);
      return { name, kind, text, value: (kind === "list" || kind === "tags") && typeof value === "string" ? value.split(kind === "tags" ? /[,\s]+/ : /,\s*/).filter(Boolean) : value, complex };
    });
  }
  has(name: string) {
    return !!pairOf(rootOf(this.doc), name);
  }
  /** These return `false` when only the source can make the change. */
  set(name: string, value: PropertyValue): boolean {
    return this.apply(setValue(this.yaml, name, value));
  }
  /** Also `false` if the name is already in use. */
  rename(name: string, to: string): boolean {
    return !!to && to !== name && this.has(name) && !this.has(to) && this.apply(renameKey(this.yaml, name, to));
  }
  remove(name: string): boolean {
    return this.has(name) && this.apply(removeKey(this.yaml, name));
  }
  /** Empty when nothing is left, not even a comment. */
  toString() {
    return this.yaml.trim() ? this.yaml : "";
  }
}

/** Value for another type, without losing what can be kept. */
export function convertValue(value: PropertyValue, kind: PropertyKind): PropertyValue {
  const text = Array.isArray(value) ? value.join(", ") : value === null ? "" : String(value);
  switch (kind) {
    case "list":
    case "tags":
      return Array.isArray(value) ? value : text ? [text] : [];
    case "number": {
      const n = Number(text);
      // Rounding a long number would lose digits.
      if (Number.isInteger(n) && !Number.isSafeInteger(n)) return value;
      return text.trim() && Number.isFinite(n) ? n : null;
    }
    case "checkbox":
      return value === true || /^(true|yes|1)$/i.test(text);
    case "date":
      return /^\d{4}-\d{2}-\d{2}/.exec(text)?.[0] ?? null;
    case "datetime":
      return DATETIME.test(text) ? text : DATE.test(text) ? `${text}T00:00` : null;
    default:
      return text || null;
  }
}
