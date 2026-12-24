import { describe, expect, it } from "vitest";
import { geometry, leaf, leaves, neighbor, removeLeaf, resizeSplit, splitLeaf, type LayoutNode, type Split } from "@/lib/layout";
import { parseLayout, toJson } from "@/lib/workspace";

const L = (id: string) => leaf({ kind: "settings" }, id);
/** a | (b em cima de c) */
const grid = () => splitLeaf(splitLeaf(L("a"), "a", "row", L("b")), "b", "col", L("c"));

describe("árvore de painéis", () => {
  it("mesma direção entra como irmão e divide só o espaço de origem", () => {
    const root = splitLeaf(splitLeaf(L("a"), "a", "row", L("b")), "b", "row", L("c")) as Split;
    expect(root.children.map((c) => c.id)).toEqual(["a", "b", "c"]);
    expect(root.sizes).toEqual([0.5, 0.25, 0.25]);
  });
  it("preserva a identidade das folhas ao dividir", () => {
    const a = L("a");
    expect(leaves(splitLeaf(a, "a", "col", L("b")))[0]).toBe(a);
  });
  it("remover desfaz splits de um filho e redistribui o espaço", () => {
    expect(removeLeaf(L("a"), "a")).toBeNull();
    const root = removeLeaf(grid(), "b") as Split;
    expect(root.children.map((c) => c.id)).toEqual(["a", "c"]);
    const three = splitLeaf(splitLeaf(L("a"), "a", "row", L("b")), "b", "row", L("c"));
    const sizes = (removeLeaf(three, "a") as Split).sizes;
    expect(sizes[0] + sizes[1]).toBeCloseTo(1);
  });
  it("geometria cobre a área toda e as divisórias respeitam o mínimo", () => {
    const root = grid();
    const { rects, dividers } = geometry(root);
    expect([...rects.values()].reduce((s, r) => s + r.w * r.h, 0)).toBeCloseTo(1);
    expect(dividers).toHaveLength(2);
    const resized = resizeSplit(root, root.id, 0, 5) as Split;
    expect(resized.sizes[1]).toBeCloseTo(0.1);
    expect(resized.sizes[0] + resized.sizes[1]).toBeCloseTo(1);
  });
  it("navega ao vizinho mais alinhado", () => {
    expect([neighbor(grid(), "a", "right"), neighbor(grid(), "c", "up"), neighbor(grid(), "c", "left"), neighbor(grid(), "a", "left")]).toEqual(["b", "b", "a", null]);
  });
});

describe("workspace salvo", () => {
  it("vai e volta, com ids novos", () => {
    const back = parseLayout(toJson({ version: 1, active: 0, tabs: [{ root: grid() }] }));
    const shape = (n: LayoutNode): unknown => (n.type === "leaf" ? n.pane : [n.dir, n.sizes, n.children.map(shape)]);
    expect(shape(back!.tabs[0].root)).toEqual(shape(grid()));
    expect(back!.tabs[0].root.id).not.toBe(grid().id);
  });
  it("descarta só o que é inválido", () => {
    const bad = { type: "split", dir: "row", sizes: ["x"], children: [{ type: "leaf", pane: { kind: "nada" } }, { type: "leaf", pane: { kind: "terminal", source: { type: "ssh", hostId: "h" } } }] };
    const parsed = parseLayout({ version: 1, active: 9, tabs: [{ root: bad }, null, { root: { type: "leaf", pane: { kind: "editor", file: {} } } }] });
    expect(parsed?.tabs).toHaveLength(1);
    expect(parsed?.active).toBe(0);
    expect(parsed?.tabs[0].root).toMatchObject({ type: "leaf", pane: { source: { type: "ssh", hostId: "h", cwd: null } } });
    expect([parseLayout(null), parseLayout({ version: 2, tabs: [] }), parseLayout("x")]).toEqual([null, null, null]);
  });
  it("não abre queries sozinho: autoRun não é restaurado", () => {
    const parsed = parseLayout({ version: 1, active: 0, tabs: [{ root: { type: "leaf", pane: { kind: "database", connectionId: "d", queries: [{ sql: "DROP TABLE x" }], autoRun: true } } }] });
    expect(leaves(parsed!.tabs[0].root)[0].pane).not.toHaveProperty("autoRun");
  });
});
