/** Properties of a note, edited in the YAML itself so that comments and order stay. */
import { isAlias, isMap, isScalar, isSeq, parseDocument, Scalar, type Document } from "yaml";

export const PROPERTY_KINDS = ["text", "list", "number", "checkbox", "date", "datetime", "tags"] as const;
export type PropertyKind = (typeof PROPERTY_KINDS)[number];
export type PropertyValue = string | number | boolean | null | string[];
export interface Property {
  name: string;
  kind: PropertyKind;
  value: PropertyValue;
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

export class Properties {
  private constructor(private readonly doc: Document) {}

  /** `null` when the YAML is not valid or is not a list of names and values. */
  static parse(yaml: string): Properties | null {
    try {
      const doc = parseDocument(yaml, { keepSourceTokens: false });
      if (doc.errors.length || (doc.contents !== null && !isMap(doc.contents))) return null;
      if (isMap(doc.contents) && doc.contents.items.some((p) => !isScalar(p.key))) return null;
      return new Properties(doc);
    } catch {
      return null;
    }
  }
  private get pairs() {
    return isMap(this.doc.contents) ? this.doc.contents.items : [];
  }
  private pair(name: string) {
    return this.pairs.find((p) => String((p.key as Scalar).value) === name);
  }
  private read(node: unknown): { value: PropertyValue; complex: boolean } {
    if (node === null || node === undefined) return { value: null, complex: false };
    if (isScalar(node)) {
      const { value } = node;
      if (typeof value === "number") {
        // More digits than a number holds: the text shows what is written.
        const exact = node.source !== undefined && !Number.isSafeInteger(value) && Number.isInteger(value);
        return { value: exact ? node.source! : value, complex: false };
      }
      return { value: value === null || typeof value === "boolean" || typeof value === "string" ? value : (node.source ?? ""), complex: false };
    }
    if (isSeq(node) && node.items.every((i) => isScalar(i) && i.value !== null)) return { value: node.items.map((i) => ((i as Scalar).source ?? String((i as Scalar).value))), complex: false };
    // `[[link]]` without quotes is a list inside a list.
    if (isSeq(node) || isMap(node) || isAlias(node)) return { value: JSON.stringify(node), complex: true };
    return { value: null, complex: true };
  }
  list(types: Readonly<Record<string, string | undefined>> = {}): Property[] {
    return this.pairs.map((p) => {
      const name = String((p.key as Scalar).value);
      const { value, complex } = this.read(p.value);
      const declared = Object.hasOwn(types, name) ? types[name] : undefined;
      const kind = complex ? "text" : isKind(declared) && fits(declared, value) ? declared : guess(name, value);
      return { name, kind, value: (kind === "list" || kind === "tags") && typeof value === "string" ? value.split(kind === "tags" ? /[,\s]+/ : /,\s*/).filter(Boolean) : value, complex };
    });
  }
  has(name: string) {
    return !!this.pair(name);
  }
  set(name: string, value: PropertyValue) {
    const pair = this.pair(name);
    const node = value === null ? new Scalar(null) : this.doc.createNode(value);
    if (value === null) (node as Scalar).source = "";
    if (!pair) {
      if (!isMap(this.doc.contents)) this.doc.contents = this.doc.createNode({});
      // A `{}` would write everything in one line.
      (this.doc.contents as unknown as { flow: boolean }).flow = false;
      this.doc.set(this.doc.createNode(name), node);
      return;
    }
    const old = pair.value;
    if (isScalar(old) && isScalar(node)) {
      node.comment = old.comment;
      node.commentBefore = old.commentBefore;
    } else if (isSeq(old) && isSeq(node)) {
      node.flow = old.flow;
      node.comment = old.comment;
      node.commentBefore = old.commentBefore;
      // Items that stay keep their quotes and comments.
      const kept = [...old.items];
      node.items = (node.items as unknown[]).map((item) => {
        const at = kept.findIndex((k) => isScalar(k) && (k.source ?? String(k.value)) === String((item as Scalar).value));
        return at < 0 ? item : kept.splice(at, 1)[0];
      }) as typeof node.items;
    }
    pair.value = node;
  }
  /** `false` if the name is already in use. */
  rename(name: string, to: string): boolean {
    const pair = this.pair(name);
    if (!pair || !to || (to !== name && this.has(to))) return false;
    const key = this.doc.createNode(to) as Scalar;
    key.commentBefore = (pair.key as Scalar).commentBefore;
    key.spaceBefore = (pair.key as Scalar).spaceBefore;
    pair.key = key;
    return true;
  }
  remove(name: string) {
    const { contents } = this.doc;
    if (isMap(contents)) contents.items = contents.items.filter((p) => String((p.key as Scalar).value) !== name);
  }
  toString() {
    return this.pairs.length || this.doc.comment || this.doc.commentBefore ? this.doc.toString({ lineWidth: 0, nullStr: "", flowCollectionPadding: false }).replace(/^\{\}\n?/m, "") : "";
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
