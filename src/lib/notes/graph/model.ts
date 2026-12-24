import type { NoteGraph } from "@/ipc/bindings/NoteGraph";
import type { NoteGraphNode } from "@/ipc/bindings/NoteGraphNode";

/** Survives a refresh: the same item keeps its place. */
export const nodeKey = (n: NoteGraphNode) => `${n.kind}:${n.id}`;

export class GraphModel {
  readonly nodes: readonly NoteGraphNode[];
  readonly keys: string[];
  readonly edges: Uint32Array<ArrayBuffer>;
  readonly degree: Uint32Array;
  readonly radii: Float32Array<ArrayBuffer>;
  /** `x, y` of each node. */
  positions: Float32Array;
  private readonly around: number[][];

  constructor(graph: NoteGraph, previous?: GraphModel) {
    this.nodes = graph.nodes;
    this.keys = graph.nodes.map(nodeKey);
    const n = graph.nodes.length;
    const valid = graph.edges.filter(([a, b]) => a !== b && a < n && b < n);
    this.edges = new Uint32Array(valid.flat());
    this.degree = new Uint32Array(n);
    this.around = Array.from({ length: n }, () => []);
    for (const [a, b] of valid) {
      this.degree[a]++;
      this.degree[b]++;
      this.around[a].push(b);
      this.around[b].push(a);
    }
    this.radii = Float32Array.from(this.degree, (d) => Math.min(22, 4 + Math.sqrt(d) * 2));
    this.positions = new Float32Array(n * 2).fill(NaN);
    if (previous) {
      const at = new Map(previous.keys.map((k, i) => [k, i]));
      this.keys.forEach((k, i) => {
        const old = at.get(k);
        if (old !== undefined) this.positions.set(previous.positions.subarray(old * 2, old * 2 + 2), i * 2);
      });
    }
  }
  /** Same items and links: there is nothing to lay out again. */
  sameShape(other: GraphModel | null): boolean {
    return !!other && this.keys.length === other.keys.length && this.edges.length === other.edges.length && this.keys.every((k, i) => k === other.keys[i]) && this.edges.every((e, i) => e === other.edges[i]);
  }
  neighbors(i: number): readonly number[] {
    return this.around[i] ?? [];
  }
  /** Node at a point, with some slack for the small ones. */
  hit(x: number, y: number, slack: number): number {
    let best = -1;
    let least = Infinity;
    for (let i = 0; i < this.nodes.length; i++) {
      const d = Math.hypot(this.positions[i * 2] - x, this.positions[i * 2 + 1] - y) - this.radii[i];
      if (d <= slack && d < least) [best, least] = [i, d];
    }
    return best;
  }
  bounds(): { x: number; y: number; width: number; height: number } | null {
    let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
    for (let i = 0; i < this.nodes.length; i++) {
      const [x, y, r] = [this.positions[i * 2], this.positions[i * 2 + 1], this.radii[i]];
      if (Number.isNaN(x)) continue;
      x0 = Math.min(x0, x - r);
      y0 = Math.min(y0, y - r);
      x1 = Math.max(x1, x + r);
      y1 = Math.max(y1, y + r);
    }
    return x0 === Infinity ? null : { x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
  }
}
/** Opacity of the labels: the ones with more links appear first when zooming in. */
export const labelAlpha = (zoom: number, radius: number) => Math.min(1, Math.max(0, (zoom * (radius / 6) - 0.7) / 0.5));
