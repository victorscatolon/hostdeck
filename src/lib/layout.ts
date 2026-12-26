/**
 * Pane tree. Pure functions: the tree only describes the geometry, and the panes are drawn
 * in a flat list by id. That way, splitting or closing never remounts a live terminal.
 */
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { ApiRunItem } from "@/ipc/bindings/ApiRunItem";
import type { FileRef } from "@/ipc/bindings/FileRef";
import type { ObserveQuery } from "@/ipc/bindings/ObserveQuery";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { TerminalSource } from "@/ipc/commands";

export interface QueryDraft {
  title: string;
  sql: string;
  savedQueryId: string | null;
}
/** Tab of a collection: a saved request, or one not saved yet, with only the draft. */
export interface OpenRequest {
  requestId: string | null;
  draft?: ApiRequest;
}
/** Live preview, plain Markdown or reading. */
export type NoteMode = "live" | "source" | "read";
export type SingletonKind = "git" | "deck" | "terminals" | "apis" | "tunnels" | "containers" | "snippets" | "dashboards" | "boards" | "credentials" | "identities" | "agents" | "sync" | "settings";
export type PaneSpec =
  | { kind: SingletonKind }
  | { kind: "terminal"; source: TerminalSource }
  | { kind: "desktop"; connectionId: string }
  | { kind: "files"; left: FileRef; right: FileRef }
  | { kind: "editor"; file: FileRef; line?: number }
  | { kind: "note"; noteId: string; mode?: NoteMode; subpath?: string | null }
  | { kind: "noteGraph"; notebookId: string; /** Local graph of a note. */ noteId: string | null }
  | { kind: "noteFile"; fileId: string }
  | { kind: "database"; connectionId: string; queries: QueryDraft[]; autoRun?: boolean }
  | { kind: "api"; collectionId: string; open: OpenRequest[]; active: number }
  | { kind: "apiRun"; collectionId: string; /** Empty is the whole collection. */ items: ApiRunItem[] }
  /** `title` is the last one known, for the tab. */
  | { kind: "pull"; accountId: string; project: string; number: number; title: string }
  | { kind: "issue"; accountId: string; project: string; number: number; title: string }
  | { kind: "dashboard"; dashboardId: string }
  /** `linkId` is `BoardLink.id`. */
  | { kind: "board"; linkId: string }
  /** One card by itself. `title` is the last one known, for the tab. */
  | { kind: "card"; accountId: string; boardId: string; cardId: string; title: string }
  | { kind: "explore"; source: SourceRef | null; query?: ObserveQuery; minutes?: number }
  /** Page of an application; `service` is `Resource.id`. */
  | { kind: "service"; source: SourceRef; service: string; name: string; environment: string };
export type PaneKind = PaneSpec["kind"];

export type SplitDir = "row" | "col";
export interface Leaf {
  type: "leaf";
  id: string;
  pane: PaneSpec;
}
export interface Split {
  type: "split";
  id: string;
  dir: SplitDir;
  /** Fractions that add up to 1. */
  sizes: number[];
  children: LayoutNode[];
}
export type LayoutNode = Leaf | Split;

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}
export interface Divider extends Rect {
  splitId: string;
  index: number;
  dir: SplitDir;
  /** Size of the split along the axis, as a fraction of the total area: converts pixels into proportion. */
  span: number;
}

export const newId = () => crypto.randomUUID();
export const leaf = (pane: PaneSpec, id: string = newId()): Leaf => ({ type: "leaf", id, pane });
export const MIN_SIZE = 0.1;

export function leaves(node: LayoutNode): Leaf[] {
  return node.type === "leaf" ? [node] : node.children.flatMap(leaves);
}

export function findLeaf(node: LayoutNode, id: string): Leaf | undefined {
  return leaves(node).find((l) => l.id === id);
}

export function splitLeaf(node: LayoutNode, leafId: string, dir: SplitDir, added: Leaf): LayoutNode {
  if (node.type === "leaf") {
    if (node.id !== leafId) return node;
    return { type: "split", id: newId(), dir, sizes: [0.5, 0.5], children: [node, added] };
  }
  const at = node.children.findIndex((c) => c.type === "leaf" && c.id === leafId);
  if (at >= 0 && node.dir === dir) {
    // Same direction: goes in as a sibling, splitting only the space of the source pane.
    const half = node.sizes[at] / 2;
    const sizes = [...node.sizes];
    sizes.splice(at, 1, half, half);
    const children = [...node.children];
    children.splice(at + 1, 0, added);
    return { ...node, sizes, children };
  }
  return { ...node, children: node.children.map((c) => splitLeaf(c, leafId, dir, added)) };
}

/** Removes the pane and undoes splits with a single child. `null` when nothing is left. */
export function removeLeaf(node: LayoutNode, leafId: string): LayoutNode | null {
  if (node.type === "leaf") return node.id === leafId ? null : node;
  const children: LayoutNode[] = [];
  const sizes: number[] = [];
  node.children.forEach((c, i) => {
    const kept = removeLeaf(c, leafId);
    if (!kept) return;
    children.push(kept);
    sizes.push(node.sizes[i]);
  });
  if (children.length === 0) return null;
  if (children.length === 1) return children[0];
  const total = sizes.reduce((a, b) => a + b, 0);
  return { ...node, children, sizes: sizes.map((s) => s / total) };
}

export function mapLeaf(node: LayoutNode, leafId: string, fn: (l: Leaf) => Leaf): LayoutNode {
  if (node.type === "leaf") return node.id === leafId ? fn(node) : node;
  return { ...node, children: node.children.map((c) => mapLeaf(c, leafId, fn)) };
}

export const withNewIds = (node: LayoutNode): LayoutNode =>
  node.type === "leaf" ? { ...node, id: newId() } : { ...node, id: newId(), children: node.children.map(withNewIds) };

/** Moves the divider `index` by `delta` (fraction of the split), respecting the minimum. */
export function resizeSplit(node: LayoutNode, splitId: string, index: number, delta: number): LayoutNode {
  if (node.type === "leaf") return node;
  if (node.id !== splitId) {
    return { ...node, children: node.children.map((c) => resizeSplit(c, splitId, index, delta)) };
  }
  const pair = node.sizes[index] + node.sizes[index + 1];
  const min = Math.min(MIN_SIZE, pair / 2);
  const first = Math.min(pair - min, Math.max(min, node.sizes[index] + delta));
  const sizes = [...node.sizes];
  sizes[index] = first;
  sizes[index + 1] = pair - first;
  return { ...node, sizes };
}

export function geometry(root: LayoutNode): { rects: Map<string, Rect>; dividers: Divider[] } {
  const rects = new Map<string, Rect>();
  const dividers: Divider[] = [];
  const walk = (node: LayoutNode, r: Rect) => {
    if (node.type === "leaf") {
      rects.set(node.id, r);
      return;
    }
    const row = node.dir === "row";
    let at = 0;
    node.children.forEach((c, i) => {
      const size = node.sizes[i];
      const child = row
        ? { x: r.x + at * r.w, y: r.y, w: size * r.w, h: r.h }
        : { x: r.x, y: r.y + at * r.h, w: r.w, h: size * r.h };
      walk(c, child);
      at += size;
      if (i < node.children.length - 1) {
        dividers.push({
          splitId: node.id,
          index: i,
          dir: node.dir,
          span: row ? r.w : r.h,
          x: row ? child.x + child.w : r.x,
          y: row ? r.y : child.y + child.h,
          w: row ? 0 : r.w,
          h: row ? r.h : 0,
        });
      }
    });
  };
  walk(root, { x: 0, y: 0, w: 1, h: 1 });
  return { rects, dividers };
}

export type Direction = "left" | "right" | "up" | "down";

/** Nearest neighbouring pane in the direction, for keyboard navigation. */
export function neighbor(root: LayoutNode, from: string, direction: Direction): string | null {
  const { rects } = geometry(root);
  const a = rects.get(from);
  if (!a) return null;
  const eps = 1e-6;
  let best: { id: string; score: number } | null = null;
  for (const [id, b] of rects) {
    if (id === from) continue;
    const gap =
      direction === "left"
        ? a.x - (b.x + b.w)
        : direction === "right"
          ? b.x - (a.x + a.w)
          : direction === "up"
            ? a.y - (b.y + b.h)
            : b.y - (a.y + a.h);
    if (gap < -eps) continue;
    const horizontal = direction === "left" || direction === "right";
    const off = horizontal
      ? Math.abs(a.y + a.h / 2 - (b.y + b.h / 2))
      : Math.abs(a.x + a.w / 2 - (b.x + b.w / 2));
    const score = gap * 10 + off;
    if (!best || score < best.score) best = { id, score };
  }
  return best?.id ?? null;
}
