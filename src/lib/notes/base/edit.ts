/**
 * The parts of a `.base` file that the visual editor changes. Only the text of what changes is
 * written, so comments, order, numbers and everything the editor does not know stay.
 */
import { isMap, isScalar, isSeq, type Document, type Pair, type YAMLMap } from "yaml";
import { eolOf, pairOf, pairsOf, parseMap, removeIn, renameIn, rootOf, setIn, setItems, type Item, type Style } from "@/lib/notes/yaml";

export const OPERATORS = ["is", "isNot", "contains", "containsNot", "startsWith", "gt", "gte", "lt", "lte", "isEmpty", "isNotEmpty", "hasTag", "hasNotTag", "inFolder", "notInFolder"] as const;
export type Operator = (typeof OPERATORS)[number];
export const needsValue = (op: Operator) => op !== "isEmpty" && op !== "isNotEmpty";
const FILE_TESTS: Partial<Record<Operator, string>> = { hasTag: "file.hasTag", hasNotTag: "!file.hasTag", inFolder: "file.inFolder", notInFolder: "!file.inFolder" };
/** These are about the file, whatever the property. */
export const isFileTest = (op: Operator) => op in FILE_TESTS;
export interface Rule {
  kind: "rule";
  /** `note.x`, `file.x` or `formula.x`. */
  property: string;
  op: Operator;
  value: string;
  /** Always between quotes, even if it looks like a number. */
  quoted: boolean;
}
/** Expression that does not fit in a rule, edited as text. */
export interface Expression {
  kind: "expression";
  text: string;
}
/** Group inside a group: only the source changes it. `at` is its place in the file. */
export interface Nested {
  kind: "nested";
  at: number;
  text: string;
}
export type Condition = Rule | Expression | Nested;
export interface Filters {
  /** `null` for `not` or several groups together, which only the source changes. */
  mode: "and" | "or" | null;
  conditions: Condition[];
}
export interface SortKey {
  property: string;
  desc: boolean;
}

export const columnId = (id: string) => (/^(note|file|formula)\../.test(id) ? id : `note.${id}`);
/** How a property is written in lists such as `order`: the prefix of the notes is only for when it is needed. */
const shortId = (id: string) => {
  const bare = id.replace(/^note\./, "");
  return id.startsWith("note.") && !/^(note|file|formula)\./.test(bare) ? bare : id;
};

// Expressions

const WORD = /^[\p{L}_][\p{L}\p{N}_]*$/u;
export function propertyExpression(id: string): string {
  const dot = id.indexOf(".");
  const [scope, name] = [id.slice(0, dot), id.slice(dot + 1)];
  if (WORD.test(name)) return scope === "note" && !["note", "file", "formula", "this", "true", "false", "null"].includes(name) ? name : id;
  return `${scope}[${JSON.stringify(name)}]`;
}
function parseProperty(text: string): string | null {
  const m = /^(?:(note|file|formula)\.)?([\p{L}_][\p{L}\p{N}_]*)$/u.exec(text);
  if (m) return m[1] ? `${m[1]}.${m[2]}` : ["true", "false", "null", "this", "file", "note", "formula"].includes(m[2]) ? null : `note.${m[2]}`;
  const quoted = /^(note|file|formula)\[("(?:[^"\\]|\\.)*")\]$/.exec(text);
  const name = quoted && literal(quoted[2]);
  return name ? `${quoted[1]}.${name.value}` : null;
}
function literal(text: string): { value: string; quoted: boolean } | null {
  if (/^-?\d+(\.\d+)?$/.test(text) || text === "true" || text === "false") return { value: text, quoted: false };
  if (/^"(?:[^"\\]|\\.)*"$/.test(text)) {
    try {
      return { value: JSON.parse(text) as string, quoted: true };
    } catch {
      return null;
    }
  }
  return /^'[^'\\]*'$/.test(text) ? { value: text.slice(1, -1), quoted: true } : null;
}
const COMPARE: Record<string, Operator> = { "==": "is", "!=": "isNot", ">": "gt", ">=": "gte", "<": "lt", "<=": "lte" };
const SIGN = Object.fromEntries(Object.entries(COMPARE).map(([sign, op]) => [op, sign])) as Partial<Record<Operator, string>>;

export function parseCondition(source: string): Rule | Expression {
  const text = source.trim();
  const other: Expression = { kind: "expression", text: source };
  const call = /^(!?)\s*(.+?)\.(contains|startsWith|isEmpty|hasTag|inFolder)\((.*)\)$/s.exec(text);
  if (call) {
    const [, not, target, method, args] = call;
    const value = args.trim() ? literal(args.trim()) : null;
    if (method === "hasTag" || method === "inFolder") {
      const op = method === "hasTag" ? (not ? "hasNotTag" : "hasTag") : not ? "notInFolder" : "inFolder";
      return target === "file" && value ? { kind: "rule", property: "file.name", op, ...value } : other;
    }
    const property = parseProperty(target);
    if (!property) return other;
    if (method === "isEmpty") return args.trim() ? other : { kind: "rule", property, op: not ? "isNotEmpty" : "isEmpty", value: "", quoted: true };
    if (!value || (not && method === "startsWith")) return other;
    return { kind: "rule", property, op: method === "startsWith" ? "startsWith" : not ? "containsNot" : "contains", ...value };
  }
  const compare = /^(.+?)\s*(==|!=|>=|<=|>|<)\s*(.+)$/s.exec(text);
  const property = compare && parseProperty(compare[1]);
  const value = compare && literal(compare[3].trim());
  return property && value ? { kind: "rule", property, op: COMPARE[compare[2]], ...value } : other;
}
export function writeCondition(c: Rule | Expression): string {
  if (c.kind === "expression") return c.text;
  const plain = !c.quoted && (/^-?\d+(\.\d+)?$/.test(c.value) || c.value === "true" || c.value === "false");
  const value = plain ? c.value : JSON.stringify(c.value);
  const property = propertyExpression(c.property);
  switch (c.op) {
    case "hasTag": case "hasNotTag": return `${FILE_TESTS[c.op]}(${JSON.stringify(c.value.replace(/^#/, ""))})`;
    case "inFolder": case "notInFolder": return `${FILE_TESTS[c.op]}(${JSON.stringify(c.value)})`;
    case "isEmpty": return `${property}.isEmpty()`;
    case "isNotEmpty": return `!${property}.isEmpty()`;
    case "contains": return `${property}.contains(${value})`;
    case "containsNot": return `!${property}.contains(${value})`;
    case "startsWith": return `${property}.startsWith(${value})`;
    default: return `${property} ${SIGN[c.op]} ${value}`;
  }
}

// File

/** Text, number or boolean; anything else has no text. */
function textOf(node: unknown): string | null {
  const value = isScalar(node) ? node.value : null;
  return typeof value === "string" ? value : typeof value === "number" || typeof value === "boolean" ? String(value) : null;
}

/** `null` when the YAML is not valid or the views are not a list. */
function parseBase(text: string): Document | null {
  const doc = parseMap(text);
  const views = doc && rootOf(doc)?.get("views", true);
  return views && !(isScalar(views) && views.value === null) && !(isSeq(views) && views.items.every((v) => isMap(v))) ? null : doc;
}

export class BaseFile {
  private constructor(private doc: Document, private text: string) {}

  /** `null` when the YAML is not valid: then only the source can be edited. */
  static parse(source: string): BaseFile | null {
    const doc = parseBase(source);
    return doc && new BaseFile(doc, source);
  }
  toString(): string {
    return this.text;
  }
  private get style(): Style {
    const dash = /^( *)\S[^\n]*:[ \t]*\r?\n( *)- /m.exec(this.text);
    return { eol: eolOf(this.text), step: Math.min(8, Math.max(2, /^( +)\S/m.exec(this.text)?.[1].length ?? 2)), tight: !!dash && dash[2].length <= dash[1].length };
  }
  /** An edit that would leave something invalid is not made. */
  private apply(edit: () => string) {
    try {
      const text = edit();
      const doc = parseBase(text);
      if (doc) [this.doc, this.text] = [doc, text];
    } catch {
      // Something has no position in the text: it stays as it is.
    }
  }
  private get root(): YAMLMap | null {
    return rootOf(this.doc);
  }
  private set(holder: () => YAMLMap | null, field: string, value: unknown, first = false) {
    this.apply(() => setIn(this.text, holder(), field, value, this.style, first));
  }
  private remove(holder: YAMLMap | null, field: string) {
    const pair = pairOf(holder, field);
    if (pair) this.apply(() => removeIn(this.text, holder!, pair));
  }
  private items(holder: YAMLMap, pair: Pair, items: Item[]) {
    this.apply(() => setItems(this.text, holder, pair, items, this.style));
  }
  /** Without views in the file there is one, implied; changing it writes it. */
  private view(at: number): YAMLMap | null {
    if (!this.views.length) this.addView("table", "Table");
    return this.readView(at) ?? this.readView(0);
  }
  private readView(at: number): YAMLMap | null {
    const views = isMap(this.doc.contents) ? this.doc.contents.get("views", true) : null;
    return isSeq(views) ? ((views.items[at] as YAMLMap | undefined) ?? null) : null;
  }

  get views(): { name: string; kind: string }[] {
    const views = isMap(this.doc.contents) ? this.doc.contents.get("views", true) : null;
    return isSeq(views) ? (views.items as YAMLMap[]).map((v, i) => ({ name: textOf(v.get("name", true)) ?? `View ${i + 1}`, kind: textOf(v.get("type", true)) ?? "table" })) : [];
  }
  get formulas(): string[] {
    const map = isMap(this.doc.contents) ? this.doc.contents.get("formulas", true) : null;
    return isMap(map) ? map.items.map((p) => textOf(p.key) ?? "").filter(Boolean) : [];
  }
  addView(kind: string, name: string) {
    const pair = pairOf(this.root, "views");
    const value = { type: kind, name };
    if (pair && isSeq(pair.value)) this.items(this.root!, pair, [...pair.value.items.map((_, keep) => ({ keep })), { value }]);
    else this.set(() => this.root, "views", [value]);
  }
  removeView(at: number) {
    const pair = pairOf(this.root, "views");
    if (pair && isSeq(pair.value)) this.items(this.root!, pair, pair.value.items.flatMap((_, keep) => (keep === at ? [] : [{ keep }])));
  }
  setView(at: number, field: "name" | "type" | "image", value: string | null) {
    const view = this.view(at);
    if (value) this.set(() => view, field, value);
    else this.remove(view, field);
  }
  image(at: number): string | null {
    const id = textOf(this.readView(at)?.get("image", true));
    return id && columnId(id);
  }

  columns(at: number): string[] {
    const order = this.readView(at)?.get("order", true);
    return isSeq(order) ? order.items.flatMap((i) => textOf(i) ?? []).map(columnId) : [];
  }
  setColumns(at: number, ids: string[]) {
    this.setList(this.view(at), "order", ids, (node) => columnId(textOf(node) ?? ""), (id) => id, shortId);
  }
  sorting(at: number): SortKey[] {
    const sort = this.readView(at)?.get("sort", true);
    return isSeq(sort) ? sort.items.flatMap((i) => this.readKey(i) ?? []) : [];
  }
  setSort(at: number, keys: SortKey[]) {
    const same = (k: SortKey) => `${k.property} ${k.desc}`;
    this.setList(this.view(at), "sort", keys, (node) => {
      const k = this.readKey(node);
      return k ? same(k) : "";
    }, same, writeKey);
  }
  group(at: number): SortKey | null {
    return this.readKey(this.readView(at)?.get("groupBy", true));
  }
  setGroup(at: number, key: SortKey | null) {
    const view = this.view(at);
    if (key) this.set(() => view, "groupBy", writeKey(key));
    else this.remove(view, "groupBy");
  }
  private readKey(node: unknown): SortKey | null {
    const property = isMap(node) ? textOf(node.get("property", true) ?? node.get("column", true)) : textOf(node);
    if (!property) return null;
    return { property: columnId(property), desc: isMap(node) && textOf(node.get("direction", true))?.toUpperCase() === "DESC" };
  }
  /** Items that stay keep their lines, with their comments and quotes. */
  private setList<T>(map: YAMLMap | null, field: string, values: T[], keyOf: (node: unknown) => string, keyOfValue: (v: T) => string, write: (v: T) => unknown) {
    if (!values.length) return this.remove(map, field);
    const pair = pairOf(map, field);
    if (!pair || !isSeq(pair.value)) return this.set(() => map, field, values.map(write));
    const left = pair.value.items.map((node, i) => ({ i, key: keyOf(node) }));
    this.items(map!, pair, values.map((v) => {
      const at = left.findIndex((x) => x.key === keyOfValue(v));
      return at < 0 ? { value: write(v) } : { keep: left.splice(at, 1)[0].i };
    }));
  }

  /** Of the whole base (`null`) or of a view. */
  filters(at: number | null): Filters {
    const node = (at === null ? (isMap(this.doc.contents) ? this.doc.contents : null) : this.readView(at))?.get("filters", true);
    const [mode, items] = this.readGroup(node);
    return {
      mode,
      conditions: items.map((item, i): Condition => {
        const text = textOf(item);
        return text === null ? { kind: "nested", at: i, text: JSON.stringify(item) } : parseCondition(text);
      }),
    };
  }
  private readGroup(node: unknown): [Filters["mode"], unknown[]] {
    if (!node || (isScalar(node) && node.value === null)) return ["and", []];
    if (isScalar(node)) return ["and", [node]];
    if (isSeq(node)) return ["and", node.items];
    if (isMap(node) && !node.items.length) return ["and", []];
    if (isMap(node) && node.items.length === 1) {
      const key = textOf(node.items[0].key);
      const inner = node.items[0].value;
      if (key === "and" || key === "or") return [key, isSeq(inner) ? inner.items : inner && !(isScalar(inner) && inner.value === null) ? [inner] : []];
    }
    return [null, []];
  }
  setFilters(at: number | null, mode: "and" | "or", conditions: Condition[]) {
    const holder = () => (at === null ? this.root : this.view(at));
    const map = holder();
    const own = pairOf(map, "filters");
    const old = own?.value;
    const [oldMode, oldItems] = this.readGroup(old);
    if (oldMode === null) return;
    if (!conditions.length) return this.remove(map, "filters");
    const left = oldItems.map((node, i) => ({ i, text: textOf(node) }));
    const items = conditions.map((c): Item => {
      if (c.kind === "nested") return { keep: c.at };
      const text = writeCondition(c);
      // The same condition written in another way (spaces, quotes) is not a change.
      const i = left.findIndex((k) => k.text !== null && (k.text === text || writeCondition(parseCondition(k.text)) === text));
      return i < 0 ? { value: text } : { keep: left.splice(i, 1)[0].i };
    });
    if (own && isSeq(old) && mode === "and") return this.items(map!, own, items);
    const group = isMap(old) ? pairsOf(old).at(0) : undefined;
    if (isMap(old) && group && isSeq(group.value)) {
      this.items(old, group, items);
      if (oldMode === mode) return;
      const next = pairOf(holder(), "filters")!.value as YAMLMap;
      return this.apply(() => renameIn(this.text, next, pairsOf(next)[0], mode));
    }
    const values = items.map((x) => ("keep" in x ? (oldItems[x.keep] as { toJSON(): unknown }).toJSON() : "value" in x ? x.value : x.raw));
    // Before the views, where Obsidian puts it.
    this.set(holder, "filters", { [mode]: values }, at === null);
  }
}
const writeKey = (k: SortKey) => ({ property: shortId(k.property), direction: k.desc ? "DESC" : "ASC" });
