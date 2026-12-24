/** Force layout of the graph. Runs in the worker; the tests use it directly. */
import { forceCenter, forceCollide, forceLink, forceManyBody, forceSimulation, forceX, forceY, type Simulation, type SimulationLinkDatum, type SimulationNodeDatum } from "d3-force";

export interface LayoutInput {
  /** Pairs of positions. */
  edges: Uint32Array;
  radii: Float32Array;
  /** `x, y` of each node; `NaN` for those that have no place yet. */
  positions: Float32Array;
}
export type ToWorker =
  | ({ type: "start"; run: number; /** Without it, only the final positions are sent. */ animate: boolean } & LayoutInput)
  | { type: "drag"; node: number; x: number; y: number }
  | { type: "drop"; node: number };
export interface FromWorker {
  run: number;
  positions: Float32Array<ArrayBuffer>;
  done: boolean;
}

export class Layout {
  private readonly nodes: SimulationNodeDatum[];
  private readonly sim: Simulation<SimulationNodeDatum, SimulationLinkDatum<SimulationNodeDatum>>;

  constructor({ edges, radii, positions }: LayoutInput) {
    const n = radii.length;
    // Without a place: next to a neighbour that has one, or left for d3's spiral.
    const at = positions.slice();
    let kept = 0;
    for (let i = 0; i < n; i++) if (!Number.isNaN(at[i * 2])) kept++;
    if (kept) for (let e = 0; e < edges.length; e += 2) {
      for (const [a, b] of [[edges[e], edges[e + 1]], [edges[e + 1], edges[e]]]) {
        if (!Number.isNaN(at[a * 2]) || Number.isNaN(positions[b * 2])) continue;
        const angle = a * 2.4;
        at[a * 2] = positions[b * 2] + Math.cos(angle) * 40;
        at[a * 2 + 1] = positions[b * 2 + 1] + Math.sin(angle) * 40;
      }
    }
    this.nodes = Array.from({ length: n }, (_, i) => (Number.isNaN(at[i * 2]) ? {} : { x: at[i * 2], y: at[i * 2 + 1] }));
    const links = Array.from({ length: edges.length / 2 }, (_, i) => ({ source: edges[i * 2], target: edges[i * 2 + 1] }));
    const large = n > 1500;
    this.sim = forceSimulation(this.nodes)
      .force("link", forceLink(links).distance(60))
      .force("charge", forceManyBody().strength(-140).theta(large ? 1.2 : 0.9))
      .force("x", forceX(0).strength(0.05))
      .force("y", forceY(0).strength(0.05))
      .alphaDecay(large ? 0.035 : 0.0228)
      .stop();
    if (!large) this.sim.force("collide", forceCollide((_, i) => radii[i] + 3));
    // A graph that already had a shape only settles.
    if (kept > n / 2) this.sim.alpha(kept === n ? 0.15 : 0.4);
    else this.sim.force("center", forceCenter(0, 0).strength(0.05));
  }
  get done() {
    return this.sim.alpha() < this.sim.alphaMin() && this.sim.alphaTarget() === 0;
  }
  tick(times = 1) {
    this.sim.tick(times);
  }
  finish() {
    while (!this.done) this.sim.tick();
  }
  drag(node: number, x: number, y: number) {
    const n = this.nodes[node];
    if (!n) return;
    n.fx = x;
    n.fy = y;
    this.sim.alphaTarget(0.2);
    if (this.sim.alpha() < 0.2) this.sim.alpha(0.2);
  }
  drop(node: number) {
    const n = this.nodes[node];
    if (!n) return;
    n.fx = n.fy = null;
    this.sim.alphaTarget(0);
  }
  positions(): Float32Array<ArrayBuffer> {
    const out = new Float32Array(this.nodes.length * 2);
    this.nodes.forEach((n, i) => {
      out[i * 2] = n.x ?? 0;
      out[i * 2 + 1] = n.y ?? 0;
    });
    return out;
  }
}
