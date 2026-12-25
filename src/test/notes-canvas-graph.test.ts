import { describe, expect, it } from "vitest";
import type { NoteGraph } from "@/ipc/bindings/NoteGraph";
import { Layout } from "@/lib/notes/graph/layout";
import { GraphModel, labelAlpha } from "@/lib/notes/graph/model";

const graph = (n: number, edges: [number, number][]): NoteGraph => ({ nodes: Array.from({ length: n }, (_, i) => ({ id: `n${i}`, kind: "note", label: `Note ${i}`, path: "" })), edges });

describe("graph", () => {
  it("counts links and neighbours, ignoring invalid pairs", () => {
    const m = new GraphModel(graph(3, [[0, 1], [0, 2], [1, 1], [0, 9]]));
    expect([...m.degree]).toEqual([2, 1, 1]);
    expect(m.neighbors(0)).toEqual([1, 2]);
    expect(m.radii[0]).toBeGreaterThan(m.radii[1]);
  });
  it("keeps the places of what was already there", () => {
    const old = new GraphModel(graph(2, [[0, 1]]));
    old.positions = new Float32Array([1, 2, 3, 4]);
    const next = new GraphModel({ nodes: [{ id: "new", kind: "tag", label: "", path: "" }, old.nodes[1]], edges: [[0, 1]] }, old);
    expect([...next.positions]).toEqual([NaN, NaN, 3, 4]);
    expect(next.sameShape(old)).toBe(false);
    expect(new GraphModel(graph(2, [[0, 1]])).sameShape(old)).toBe(true);
  });
  it("finds the node under the pointer", () => {
    const m = new GraphModel(graph(2, []));
    m.positions = new Float32Array([0, 0, 100, 0]);
    expect(m.hit(102, 1, 0)).toBe(1);
    expect(m.hit(50, 0, 4)).toBe(-1);
    expect(m.bounds()).toEqual({ x: -4, y: -4, width: 108, height: 8 });
  });
  it("places linked notes closer than the others and stops", () => {
    const m = new GraphModel(graph(4, [[0, 1], [2, 3]]));
    const layout = new Layout(m);
    layout.finish();
    const p = layout.positions();
    const distance = (a: number, b: number) => Math.hypot(p[a * 2] - p[b * 2], p[a * 2 + 1] - p[b * 2 + 1]);
    expect(distance(0, 1)).toBeLessThan(distance(0, 2));
    expect([...p].every(Number.isFinite)).toBe(true);
    layout.drag(0, 500, 500);
    expect(layout.done).toBe(false);
    layout.tick(20);
    expect([...layout.positions().slice(0, 2)]).toEqual([500, 500]);
    layout.drop(0);
    layout.finish();
    expect(layout.done).toBe(true);
  });
  it("a new note starts next to the one it links to", () => {
    const first = new GraphModel(graph(3, [[0, 1]]));
    first.positions = new Float32Array([1000, 0, 1050, 0, -50, 0]);
    const next = new GraphModel(graph(4, [[0, 1], [3, 0]]), first);
    const p = new Layout(next).positions();
    expect(Math.hypot(p[6] - 1000, p[7])).toBeCloseTo(40);
  });
  it("shows labels by zoom and importance", () => {
    expect(labelAlpha(0.3, 4)).toBe(0);
    expect(labelAlpha(0.5, 22)).toBe(1);
    expect(labelAlpha(2, 5)).toBe(1);
  });
});
