import type { CanvasEdge, CanvasNode, Side } from "./model";

export interface Point {
  x: number;
  y: number;
}
export interface Box extends Point {
  width: number;
  height: number;
}
/** `x` and `y` are the point of the board at the corner of the screen. */
export interface Viewport extends Point {
  zoom: number;
}

export const MIN_ZOOM = 0.05;
export const MAX_ZOOM = 4;
export const MIN_NODE = 40;
export const clampZoom = (z: number) => Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, z));

export const toBoard = (v: Viewport, sx: number, sy: number): Point => ({ x: v.x + sx / v.zoom, y: v.y + sy / v.zoom });
export const toScreen = (v: Viewport, p: Point): Point => ({ x: (p.x - v.x) * v.zoom, y: (p.y - v.y) * v.zoom });
/** Keeps the board point under the cursor in place. */
export function zoomAt(v: Viewport, sx: number, sy: number, zoom: number): Viewport {
  const z = clampZoom(zoom);
  const p = toBoard(v, sx, sy);
  return { x: p.x - sx / z, y: p.y - sy / z, zoom: z };
}
export function fit(box: Box, w: number, h: number, maxZoom = 1, margin = 40): Viewport {
  const zoom = clampZoom(Math.min(maxZoom, Math.max(1, w - margin * 2) / Math.max(1, box.width), Math.max(1, h - margin * 2) / Math.max(1, box.height)));
  return { x: box.x + box.width / 2 - w / zoom / 2, y: box.y + box.height / 2 - h / zoom / 2, zoom };
}

export function bounds(boxes: readonly Box[]): Box | null {
  if (!boxes.length) return null;
  let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const b of boxes) {
    x0 = Math.min(x0, b.x);
    y0 = Math.min(y0, b.y);
    x1 = Math.max(x1, b.x + b.width);
    y1 = Math.max(y1, b.y + b.height);
  }
  return { x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
}
export const intersects = (a: Box, b: Box) => a.x <= b.x + b.width && b.x <= a.x + a.width && a.y <= b.y + b.height && b.y <= a.y + a.height;
export const contains = (a: Box, b: Box) => b.x >= a.x && b.y >= a.y && b.x + b.width <= a.x + a.width && b.y + b.height <= a.y + a.height;
export const boxOf = (a: Point, b: Point): Box => ({ x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), width: Math.abs(a.x - b.x), height: Math.abs(a.y - b.y) });
export const center = (b: Box): Point => ({ x: b.x + b.width / 2, y: b.y + b.height / 2 });

/** Topmost node at the point. A group only counts when nothing is over it. */
export function nodeAt(nodes: readonly CanvasNode[], p: Point): CanvasNode | null {
  const point = { ...p, width: 0, height: 0 };
  let group: CanvasNode | null = null;
  for (let i = nodes.length - 1; i >= 0; i--) {
    const n = nodes[i];
    if (!contains(n, point)) continue;
    if (n.type !== "group") return n;
    group ??= n;
  }
  return group;
}
/** The nodes and, for each group, everything inside it, which moves along. */
export function withContents(nodes: readonly CanvasNode[], ids: ReadonlySet<string>): Set<string> {
  const out = new Set(ids);
  const groups = nodes.filter((n) => n.type === "group" && ids.has(n.id));
  if (groups.length) for (const n of nodes) if (groups.some((g) => contains(g, n))) out.add(n.id);
  return out;
}

// Edges

export function sidePoint(b: Box, side: Side): Point {
  switch (side) {
    case "top": return { x: b.x + b.width / 2, y: b.y };
    case "bottom": return { x: b.x + b.width / 2, y: b.y + b.height };
    case "left": return { x: b.x, y: b.y + b.height / 2 };
    case "right": return { x: b.x + b.width, y: b.y + b.height / 2 };
  }
}
/** Side of `a` that faces the point, for edges that do not say it. */
export function facingSide(a: Box, to: Point): Side {
  const c = center(a);
  const dx = (to.x - c.x) / Math.max(1, a.width);
  const dy = (to.y - c.y) / Math.max(1, a.height);
  if (Math.abs(dx) >= Math.abs(dy)) return dx >= 0 ? "right" : "left";
  return dy >= 0 ? "bottom" : "top";
}
export function nearestSide(b: Box, p: Point): Side {
  const gaps: [Side, number][] = [["top", Math.abs(p.y - b.y)], ["right", Math.abs(p.x - b.x - b.width)], ["bottom", Math.abs(p.y - b.y - b.height)], ["left", Math.abs(p.x - b.x)]];
  return gaps.reduce((best, g) => (g[1] < best[1] ? g : best))[0];
}
const OUT: Record<Side, Point> = { top: { x: 0, y: -1 }, bottom: { x: 0, y: 1 }, left: { x: -1, y: 0 }, right: { x: 1, y: 0 } };
export type Curve = readonly [Point, Point, Point, Point];

export function curveBetween(a: Point, aSide: Side, b: Point, bSide: Side): Curve {
  const reach = Math.min(200, Math.max(30, Math.hypot(b.x - a.x, b.y - a.y) / 2));
  return [a, { x: a.x + OUT[aSide].x * reach, y: a.y + OUT[aSide].y * reach }, { x: b.x + OUT[bSide].x * reach, y: b.y + OUT[bSide].y * reach }, b];
}
export function edgeCurve(edge: CanvasEdge, from: Box, to: Box): Curve {
  const a = edge.fromSide ?? facingSide(from, center(to));
  const b = edge.toSide ?? facingSide(to, center(from));
  return curveBetween(sidePoint(from, a), a, sidePoint(to, b), b);
}
export function pointOn([a, b, c, d]: Curve, t: number): Point {
  const u = 1 - t;
  const [i, j, k, l] = [u * u * u, 3 * u * u * t, 3 * u * t * t, t * t * t];
  return { x: i * a.x + j * b.x + k * c.x + l * d.x, y: i * a.y + j * b.y + k * c.y + l * d.y };
}
export const curvePath = ([a, b, c, d]: Curve) => `M${a.x} ${a.y}C${b.x} ${b.y} ${c.x} ${c.y} ${d.x} ${d.y}`;
/** Contains the curve, since a Bézier never leaves its control points. */
export const curveBox = (c: Curve): Box => bounds(c.map((p) => ({ ...p, width: 0, height: 0 })))!;
/** Triangle that ends at the tip, which is one end of the curve. */
export function arrowHead(tip: Point, control: Point, size: number): string {
  const len = Math.hypot(tip.x - control.x, tip.y - control.y) || 1;
  const [ux, uy] = [(tip.x - control.x) / len, (tip.y - control.y) / len];
  const [bx, by] = [tip.x - ux * size, tip.y - uy * size];
  const half = size * 0.55;
  return `M${tip.x} ${tip.y}L${bx - uy * half} ${by + ux * half}L${bx + uy * half} ${by - ux * half}Z`;
}

// Snapping

export interface Guide {
  axis: "x" | "y";
  at: number;
  from: number;
  to: number;
}
export const GRID = 10;
const toGrid = (v: number) => Math.round(v / GRID) * GRID;

function snapAxis(edges: number[], others: readonly Box[], axis: "x" | "y", reach: number): { delta: number; at: number } | null {
  let best: { delta: number; at: number } | null = null;
  for (const o of others) {
    const start = o[axis];
    const size = axis === "x" ? o.width : o.height;
    for (const line of [start, start + size / 2, start + size])
      for (const e of edges) if (Math.abs(line - e) <= reach && (!best || Math.abs(line - e) < Math.abs(best.delta))) best = { delta: line - e, at: line };
  }
  return best;
}
/** Offset that aligns the moved box with its neighbours or, away from them, with the grid. */
export function snapMove(box: Box, others: readonly Box[], reach: number): { dx: number; dy: number; guides: Guide[] } {
  const guides: Guide[] = [];
  const sx = snapAxis([box.x, box.x + box.width / 2, box.x + box.width], others, "x", reach);
  const sy = snapAxis([box.y, box.y + box.height / 2, box.y + box.height], others, "y", reach);
  const dx = sx ? sx.delta : toGrid(box.x) - box.x;
  const dy = sy ? sy.delta : toGrid(box.y) - box.y;
  const moved = { ...box, x: box.x + dx, y: box.y + dy };
  if (sx) {
    const span = bounds([moved, ...others.filter((o) => [o.x, o.x + o.width / 2, o.x + o.width].some((l) => Math.abs(l - sx.at) < 0.01))])!;
    guides.push({ axis: "x", at: sx.at, from: span.y, to: span.y + span.height });
  }
  if (sy) {
    const span = bounds([moved, ...others.filter((o) => [o.y, o.y + o.height / 2, o.y + o.height].some((l) => Math.abs(l - sy.at) < 0.01))])!;
    guides.push({ axis: "y", at: sy.at, from: span.x, to: span.x + span.width });
  }
  return { dx, dy, guides };
}

/** Each letter is a side being dragged. */
export type Handle = "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";
export const HANDLES: readonly Handle[] = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];
export function resizeBox(b: Box, handle: Handle, dx: number, dy: number, snap: boolean): Box {
  const to = snap ? toGrid : Math.round;
  let [x0, y0, x1, y1] = [b.x, b.y, b.x + b.width, b.y + b.height];
  if (handle.includes("w")) x0 = Math.min(to(x0 + dx), x1 - MIN_NODE);
  if (handle.includes("e")) x1 = Math.max(to(x1 + dx), x0 + MIN_NODE);
  if (handle.includes("n")) y0 = Math.min(to(y0 + dy), y1 - MIN_NODE);
  if (handle.includes("s")) y1 = Math.max(to(y1 + dy), y0 + MIN_NODE);
  return { x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
}

export type Align = "left" | "centerX" | "right" | "top" | "centerY" | "bottom" | "spreadX" | "spreadY";
export function align(nodes: readonly CanvasNode[], how: Align): Map<string, Point> {
  const all = bounds(nodes);
  const out = new Map<string, Point>();
  if (!all) return out;
  if (how === "spreadX" || how === "spreadY") {
    const [pos, size] = how === "spreadX" ? (["x", "width"] as const) : (["y", "height"] as const);
    const sorted = [...nodes].sort((a, b) => a[pos] - b[pos]);
    const gap = (all[size] - sorted.reduce((sum, n) => sum + n[size], 0)) / Math.max(1, sorted.length - 1);
    let at = all[pos];
    for (const n of sorted) {
      out.set(n.id, { x: n.x, y: n.y, [pos]: Math.round(at) });
      at += n[size] + gap;
    }
    return out;
  }
  for (const n of nodes) {
    const p = { x: n.x, y: n.y };
    if (how === "left") p.x = all.x;
    if (how === "centerX") p.x = Math.round(all.x + (all.width - n.width) / 2);
    if (how === "right") p.x = all.x + all.width - n.width;
    if (how === "top") p.y = all.y;
    if (how === "centerY") p.y = Math.round(all.y + (all.height - n.height) / 2);
    if (how === "bottom") p.y = all.y + all.height - n.height;
    out.set(n.id, p);
  }
  return out;
}

/** Order for Tab: rows from top to bottom, each from left to right. */
export function readingOrder(nodes: readonly CanvasNode[]): string[] {
  const row = 60;
  return [...nodes].sort((a, b) => Math.floor(a.y / row) - Math.floor(b.y / row) || a.x - b.x || a.y - b.y).map((n) => n.id);
}
