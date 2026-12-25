/** JSON Canvas 1.0 (jsoncanvas.org/spec/1.0). Fields this version does not know are kept as they came. */

export type Side = "top" | "right" | "bottom" | "left";
export const SIDES: readonly Side[] = ["top", "right", "bottom", "left"];
export interface CanvasNode {
  id: string;
  /** `text`, `file`, `link`, `group` or one that this version cannot draw. */
  type: string;
  x: number;
  y: number;
  width: number;
  height: number;
  /** `"1"` to `"6"` or `#rrggbb`. */
  color?: string;
  text?: string;
  file?: string;
  subpath?: string;
  url?: string;
  label?: string;
  background?: string;
  backgroundStyle?: string;
  [extra: string]: unknown;
}
export interface CanvasEdge {
  id: string;
  fromNode: string;
  fromSide?: Side;
  fromEnd?: string;
  toNode: string;
  toSide?: Side;
  toEnd?: string;
  color?: string;
  label?: string;
  [extra: string]: unknown;
}
/** Entry that could not be understood, put back in its place on saving. */
interface Stray {
  at: number;
  value: unknown;
}
export interface CanvasDoc {
  nodes: readonly CanvasNode[];
  edges: readonly CanvasEdge[];
  strayNodes: readonly Stray[];
  strayEdges: readonly Stray[];
  /** Top level as read, which also gives the order of the keys. */
  top: Readonly<Record<string, unknown>>;
  format: { bom: boolean; eol: "\n" | "\r\n"; finalEol: boolean };
}
export type ParsedCanvas = { ok: true; doc: CanvasDoc } | { ok: false; error: string };

export const emptyCanvas = (): CanvasDoc => ({ nodes: [], edges: [], strayNodes: [], strayEdges: [], top: {}, format: { bom: false, eol: "\n", finalEol: false } });

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const isText = (v: unknown) => v === undefined || typeof v === "string";
const isSide = (v: unknown) => v === undefined || SIDES.includes(v as Side);
/** Beyond this the browser no longer places elements correctly. */
const MAX_COORD = 1e7;
const isCoord = (v: unknown) => typeof v === "number" && Math.abs(v) <= MAX_COORD;

const TEXTS = ["color", "text", "file", "subpath", "url", "label", "background", "backgroundStyle"];
const isNode = (v: unknown): v is CanvasNode =>
  isObject(v) && typeof v.id === "string" && typeof v.type === "string" && isCoord(v.x) && isCoord(v.y) && isCoord(v.width) && isCoord(v.height) &&
  (v.width as number) >= 0 && (v.height as number) >= 0 && TEXTS.every((k) => isText(v[k])) &&
  (v.type !== "text" || typeof v.text === "string") && (v.type !== "file" || typeof v.file === "string") && (v.type !== "link" || typeof v.url === "string");
const isEdge = (v: unknown): v is CanvasEdge =>
  isObject(v) && typeof v.id === "string" && typeof v.fromNode === "string" && typeof v.toNode === "string" && isSide(v.fromSide) && isSide(v.toSide) &&
  ["color", "label", "fromEnd", "toEnd"].every((k) => isText(v[k]));

function split<T extends { id: string }>(list: unknown[], valid: (v: unknown) => v is T): [T[], Stray[]] {
  const kept: T[] = [];
  const strays: Stray[] = [];
  const ids = new Set<string>();
  list.forEach((value, at) => {
    if (valid(value) && !ids.has(value.id)) {
      ids.add(value.id);
      kept.push(value);
    } else strays.push({ at, value });
  });
  return [kept, strays];
}

export function parseCanvas(source: string): ParsedCanvas {
  const bom = source.startsWith("\uFEFF");
  const text = bom ? source.slice(1) : source;
  const format: CanvasDoc["format"] = { bom, eol: text.includes("\r\n") ? "\r\n" : "\n", finalEol: /\n\s*$/.test(text) };
  if (!text.trim()) return { ok: true, doc: { ...emptyCanvas(), format } };
  let top: unknown;
  try {
    top = JSON.parse(text);
  } catch (e) {
    return { ok: false, error: e instanceof Error ? e.message : String(e) };
  }
  if (!isObject(top)) return { ok: false, error: "the top level is not an object" };
  for (const key of ["nodes", "edges"]) if (top[key] !== undefined && !Array.isArray(top[key])) return { ok: false, error: `"${key}" is not a list` };
  const [nodes, strayNodes] = split((top.nodes ?? []) as unknown[], isNode);
  const [edges, strayEdges] = split((top.edges ?? []) as unknown[], isEdge);
  return { ok: true, doc: { nodes, edges, strayNodes, strayEdges, top, format } };
}

function merge(kept: readonly unknown[], strays: readonly Stray[]): unknown[] {
  const out = [...kept];
  for (const s of strays) out.splice(Math.min(s.at, out.length), 0, s.value);
  return out;
}
/** Two levels of lines and the rest compact, as Obsidian writes: one node per line. */
export function serializeCanvas(doc: CanvasDoc): string {
  const top: Record<string, unknown> = { ...doc.top, nodes: merge(doc.nodes, doc.strayNodes), edges: merge(doc.edges, doc.strayEdges) };
  const fields = Object.entries(top).map(([key, value]) => {
    let text: string;
    if (Array.isArray(value)) text = value.length ? `[\n\t\t${value.map((v) => JSON.stringify(v)).join(",\n\t\t")}\n\t]` : "[]";
    else if (isObject(value) && Object.keys(value).length) text = `{\n\t\t${Object.entries(value).map(([k, v]) => `${JSON.stringify(k)}:${JSON.stringify(v)}`).join(",\n\t\t")}\n\t}`;
    else text = JSON.stringify(value);
    return `\t${JSON.stringify(key)}:${text}`;
  });
  const { bom, eol, finalEol } = doc.format;
  const text = `{\n${fields.join(",\n")}\n}${finalEol ? "\n" : ""}`;
  return (bom ? "\uFEFF" : "") + (eol === "\n" ? text : text.replaceAll("\n", eol));
}

/** 16 hexadecimal digits, like Obsidian's. */
export const newCanvasId = () => Array.from(crypto.getRandomValues(new Uint8Array(8)), (b) => b.toString(16).padStart(2, "0")).join("");

// Changes. They return a new document that shares what did not change, which makes the history cheap.

export function patchNodes(doc: CanvasDoc, patches: { has(id: string): boolean; get(id: string): object | undefined }): CanvasDoc {
  return { ...doc, nodes: doc.nodes.map((n) => (patches.has(n.id) ? clean({ ...n, ...patches.get(n.id) }) : n)) };
}
export function patchEdges(doc: CanvasDoc, patches: ReadonlyMap<string, Partial<CanvasEdge>>): CanvasDoc {
  return { ...doc, edges: doc.edges.map((e) => (patches.has(e.id) ? clean({ ...e, ...patches.get(e.id) }) : e)) };
}
/** A field set to `undefined` leaves the file. */
function clean<T extends object>(value: T): T {
  return Object.fromEntries(Object.entries(value).filter(([, v]) => v !== undefined)) as T;
}
export const addItems = (doc: CanvasDoc, nodes: CanvasNode[], edges: CanvasEdge[] = []): CanvasDoc => ({ ...doc, nodes: [...doc.nodes, ...nodes], edges: [...doc.edges, ...edges] });

/** Removes nodes and edges, and the edges that would be left hanging. */
export function removeItems(doc: CanvasDoc, ids: ReadonlySet<string>): CanvasDoc {
  return {
    ...doc,
    nodes: doc.nodes.filter((n) => !ids.has(n.id)),
    edges: doc.edges.filter((e) => !ids.has(e.id) && !ids.has(e.fromNode) && !ids.has(e.toNode)),
  };
}

/** Text for the clipboard: a canvas with the chosen nodes and the edges between them. */
export function copyItems(doc: CanvasDoc, ids: ReadonlySet<string>): string {
  const nodes = doc.nodes.filter((n) => ids.has(n.id));
  const edges = doc.edges.filter((e) => ids.has(e.fromNode) && ids.has(e.toNode));
  return serializeCanvas({ ...emptyCanvas(), nodes, edges });
}
/** Copies with new ids, moved by an offset. Edges to nodes outside the list are dropped. */
export function cloneItems(nodes: readonly CanvasNode[], edges: readonly CanvasEdge[], dx: number, dy: number) {
  const ids = new Map(nodes.map((n) => [n.id, newCanvasId()]));
  return {
    nodes: nodes.map((n) => ({ ...n, id: ids.get(n.id)!, x: Math.round(n.x + dx), y: Math.round(n.y + dy) })),
    edges: edges.flatMap((e) => (ids.has(e.fromNode) && ids.has(e.toNode) ? [{ ...e, id: newCanvasId(), fromNode: ids.get(e.fromNode)!, toNode: ids.get(e.toNode)! }] : [])),
  };
}

/** Only the web: other schemes would let a canvas from someone else open programs. */
export function webUrl(text: string): string | null {
  const value = text.trim();
  if (!/^https?:\/\/\S+$/i.test(value)) return null;
  try {
    return new URL(value).href;
  } catch {
    return null;
  }
}

/** The format names red, orange, yellow, green, cyan and purple; these are the closest tokens. */
export const PRESETS: Readonly<Record<string, string>> = { 1: "var(--danger)", 2: "var(--prod-mark)", 3: "var(--tag-olive)", 4: "var(--tag-green)", 5: "var(--tag-cyan)", 6: "var(--tag-indigo)" };
/** CSS colour of a node or edge. Anything that is not in the format is ignored. */
export function canvasColor(color: string | undefined): string | null {
  if (!color) return null;
  if (/^[1-6]$/.test(color)) return PRESETS[color];
  return /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.test(color) ? color : null;
}
