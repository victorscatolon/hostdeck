/**
 * The parts of a `.base` file that the visual editor changes. The YAML document itself is edited, so
 * comments, order and everything the editor does not know stay.
 */
import { isMap, isScalar, isSeq, parseDocument, YAMLMap, type Document, type YAMLSeq } from "yaml";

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

export class BaseFile {
  private constructor(private readonly doc: Document, private readonly source: string) {}

  /** `null` when the YAML is not valid: then only the source can be edited. */
  static parse(source: string): BaseFile | null {
    try {
      const doc = parseDocument(source);
      if (doc.errors.length || (doc.contents !== null && !isMap(doc.contents))) return null;
      const views = isMap(doc.contents) ? doc.contents.get("views", true) : null;
      if (views && !(isScalar(views) && views.value === null) && !(isSeq(views) && views.items.every((v) => isMap(v)))) return null;
      return new BaseFile(doc, source);
    } catch {
      return null;
    }
  }
  toString(): string {
    const dash = /^( *)\S[^\n]*:[ \t]*\r?\n( *)- /m.exec(this.source);
    const step = /^( +)\S/m.exec(this.source)?.[1].length ?? 2;
    const text = this.doc.toString({ lineWidth: 0, indentSeq: !dash || dash[2].length > dash[1].length, indent: Math.min(8, Math.max(2, step)), flowCollectionPadding: /[[{] \S/.test(this.source) });
    return this.source.includes("\r\n") ? text.replaceAll("\n", "\r\n") : text;
  }

  private get root(): YAMLMap {
    const { contents } = this.doc;
    if (isMap(contents)) {
      if (!contents.items.length) contents.flow = false;
      return contents;
    }
    const created = new YAMLMap(this.doc.schema);
    this.doc.contents = created;
    return created;
  }
  private seq(): YAMLSeq<YAMLMap> {
    const views = this.root.get("views", true);
    if (isSeq(views)) return views as YAMLSeq<YAMLMap>;
    const created = this.doc.createNode([]) as unknown as YAMLSeq<YAMLMap>;
    this.root.set("views", created);
    return created;
  }
  /** Without views in the file there is one, implied; changing it writes it. */
  private view(at: number): YAMLMap {
    const views = this.seq();
    if (!views.items.length) this.addView("table", "Table");
    return views.items[at] ?? views.items[0];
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
    this.seq().add(this.doc.createNode({ type: kind, name }));
  }
  removeView(at: number) {
    this.seq().delete(at);
  }
  setView(at: number, field: "name" | "type" | "image", value: string | null) {
    const view = this.view(at);
    if (value) view.set(field, value);
    else view.delete(field);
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
    if (key) view.set("groupBy", this.doc.createNode(writeKey(key)));
    else view.delete("groupBy");
  }
  private readKey(node: unknown): SortKey | null {
    const property = isMap(node) ? textOf(node.get("property", true) ?? node.get("column", true)) : textOf(node);
    if (!property) return null;
    return { property: columnId(property), desc: isMap(node) && textOf(node.get("direction", true))?.toUpperCase() === "DESC" };
  }
  /** Items that stay keep their node, with its comments and quotes. */
  private setList<T>(map: YAMLMap, field: string, values: T[], keyOf: (node: unknown) => string, keyOfValue: (v: T) => string, write: (v: T) => unknown) {
    if (!values.length) return void map.delete(field);
    const old = map.get(field, true);
    const kept = isSeq(old) ? [...old.items] : [];
    const items = values.map((v) => {
      const i = kept.findIndex((node) => keyOf(node) === keyOfValue(v));
      return i < 0 ? this.doc.createNode(write(v)) : kept.splice(i, 1)[0];
    });
    if (isSeq(old)) old.items = items;
    else {
      const seq = this.doc.createNode([]) as unknown as YAMLSeq;
      seq.items = items;
      map.set(field, seq);
    }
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
    const holder = at === null ? this.root : this.view(at);
    const old = holder.get("filters", true);
    const [oldMode, oldItems] = this.readGroup(old);
    if (oldMode === null) return;
    if (!conditions.length) return void holder.delete("filters");
    const kept = oldItems.map((node) => ({ node, text: textOf(node) }));
    const items = conditions.map((c) => {
      if (c.kind === "nested") return oldItems[c.at];
      const text = writeCondition(c);
      // The same condition written in another way (spaces, quotes) is not a change.
      const i = kept.findIndex((k) => k.text !== null && (k.text === text || writeCondition(parseCondition(k.text)) === text));
      return i < 0 ? this.doc.createNode(text) : kept.splice(i, 1)[0].node;
    });
    const pair = isMap(old) && old.items.length === 1 ? old.items[0] : null;
    if (pair && isSeq(pair.value)) {
      if (oldMode !== mode) pair.key = this.doc.createNode(mode);
      pair.value.items = items;
      return;
    }
    const seq = this.doc.createNode([]) as unknown as YAMLSeq;
    seq.items = items;
    const group = this.doc.createNode({}) as unknown as YAMLMap;
    group.flow = false;
    group.set(this.doc.createNode(mode), seq);
    // Before the views, where Obsidian puts it.
    if (at === null && !holder.has("filters")) holder.items.unshift(this.doc.createPair("filters", group));
    else holder.set("filters", group);
  }
}
const writeKey = (k: SortKey) => ({ property: shortId(k.property), direction: k.desc ? "DESC" : "ASC" });
