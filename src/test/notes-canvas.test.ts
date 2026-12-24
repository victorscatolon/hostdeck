import { describe, expect, it } from "vitest";
import { VaultItems } from "@/lib/notes/canvas/files";
import { align, contains, curveBetween, edgeCurve, facingSide, fit, nodeAt, pointOn, readingOrder, resizeBox, snapMove, toBoard, withContents, zoomAt } from "@/lib/notes/canvas/geometry";
import { History } from "@/lib/notes/canvas/history";
import { addItems, canvasColor, cloneItems, copyItems, parseCanvas, patchNodes, removeItems, serializeCanvas, webUrl, type CanvasDoc, type CanvasNode } from "@/lib/notes/canvas/model";

const SOURCE = `{
	"nodes":[
		{"id":"g","type":"group","x":-20,"y":-20,"width":400,"height":300,"label":"Área","future":{"a":[1,2]}},
		{"id":"a","type":"text","text":"# One\\nline","x":0,"y":0,"width":100,"height":60,"color":"4"},
		{"id":"weird","type":"video","x":900,"y":0,"width":100,"height":60},
		{"type":"text","note":"no id"},
		{"id":"b","type":"file","file":"Projects/web.md","subpath":"#Deploy","x":200,"y":100,"width":100,"height":60}
	],
	"edges":[
		{"id":"e","fromNode":"a","fromSide":"right","toNode":"b","toSide":"left","label":"uses","style":"dashed"}
	],
	"metadata":{
		"version":"1.0-1.0",
		"frontmatter":{}
	}
}`;
const parse = (s: string): CanvasDoc => {
  const r = parseCanvas(s);
  if (!r.ok) throw new Error(r.error);
  return r.doc;
};
const node = (id: string, x: number, y: number, width = 100, height = 60, type = "text"): CanvasNode => ({ id, type, text: "", x, y, width, height });

describe("JSON Canvas", () => {
  it("writes back exactly what Obsidian wrote", () => {
    expect(serializeCanvas(parse(SOURCE))).toBe(SOURCE);
    const windows = `\uFEFF${SOURCE.replaceAll("\n", "\r\n")}\r\n`;
    expect(serializeCanvas(parse(windows))).toBe(windows);
  });
  it("a change touches only its line and keeps what it does not know", () => {
    const next = serializeCanvas(patchNodes(parse(SOURCE), new Map([["a", { x: 10, color: undefined }]])));
    const before = SOURCE.split("\n");
    const changed = next.split("\n").filter((l, i) => l !== before[i]);
    expect(changed).toEqual(['\t\t{"id":"a","type":"text","text":"# One\\nline","x":10,"y":0,"width":100,"height":60},']);
  });
  it("accepts empty files and refuses what is not a canvas", () => {
    expect(parse("")).toMatchObject({ nodes: [], edges: [] });
    expect(serializeCanvas(parse("{}"))).toBe('{\n\t"nodes":[],\n\t"edges":[]\n}');
    for (const bad of ["{", "[]", "3", '{"nodes":{}}', '{"edges":1}']) expect(parseCanvas(bad).ok, bad).toBe(false);
  });
  it("does not draw invalid or repeated entries", () => {
    const doc = parse('{"nodes":[{"id":"a","type":"text","text":"","x":1e300,"y":0,"width":1,"height":1},{"id":"b","type":"text","x":0,"y":0,"width":1,"height":1},{"id":"c","type":"group","x":0,"y":0,"width":1,"height":1},{"id":"c","type":"group","x":0,"y":0,"width":1,"height":1},null]}');
    expect(doc.nodes.map((n) => n.id)).toEqual(["c"]);
    expect(doc.strayNodes).toHaveLength(4);
  });
  it("removing a node removes its edges", () => {
    const doc = removeItems(parse(SOURCE), new Set(["b"]));
    expect(doc.edges).toEqual([]);
    expect(doc.nodes.map((n) => n.id)).toEqual(["g", "a", "weird"]);
  });
  it("copies with new ids and only the inner edges", () => {
    const copied = parse(copyItems(parse(SOURCE), new Set(["a", "b"])));
    const { nodes, edges } = cloneItems(copied.nodes, copied.edges, 20, 20);
    expect(nodes[0]).toMatchObject({ x: 20, y: 20, text: "# One\nline" });
    expect(nodes[0].id).toMatch(/^[0-9a-f]{16}$/);
    expect(edges[0]).toMatchObject({ fromNode: nodes[0].id, toNode: nodes[1].id, style: "dashed" });
    expect(cloneItems([copied.nodes[0]], copied.edges, 0, 0).edges).toEqual([]);
    expect(addItems(parse(SOURCE), nodes, edges).nodes).toHaveLength(6);
  });
  it("only opens the web and only takes real colours", () => {
    expect(webUrl(" https://example.com/a?b=1 ")).toBe("https://example.com/a?b=1");
    for (const bad of ["javascript:alert(1)", "file:///etc/passwd", "https://", "https://a b", "example.com"]) expect(webUrl(bad), bad).toBeNull();
    expect(canvasColor("4")).toBe("var(--tag-green)");
    expect(canvasColor("#a1B2c3")).toBe("#a1B2c3");
    for (const bad of [undefined, "7", "red", "#12", "url(x)", "#123;x:y"]) expect(canvasColor(bad)).toBeNull();
  });
});

describe("canvas geometry", () => {
  it("zooms around the cursor", () => {
    const v = { x: 10, y: 20, zoom: 1 };
    expect(toBoard(zoomAt(v, 100, 50, 2), 100, 50)).toEqual(toBoard(v, 100, 50));
    expect(zoomAt(v, 0, 0, 99).zoom).toBe(4);
  });
  it("fits a box in the middle", () => {
    const v = fit({ x: 0, y: 0, width: 2000, height: 100 }, 1000, 500);
    expect(v.zoom).toBeCloseTo(0.46);
    expect(toBoard(v, 500, 250)).toEqual({ x: 1000, y: 50 });
  });
  it("finds the topmost node, with groups at the back", () => {
    const nodes = [node("a", 0, 0), node("b", 50, 0), { ...node("g", -10, -10, 300, 300), type: "group" }];
    expect(nodeAt(nodes, { x: 60, y: 10 })?.id).toBe("b");
    expect(nodeAt(nodes, { x: 200, y: 200 })?.id).toBe("g");
    expect(nodeAt(nodes, { x: 999, y: 0 })).toBeNull();
    expect([...withContents(nodes, new Set(["g"]))].sort()).toEqual(["a", "b", "g"]);
  });
  it("chooses sides and ends curves on them", () => {
    const [a, b] = [node("a", 0, 0), node("b", 500, 20)];
    expect(facingSide(a, { x: 500, y: 0 })).toBe("right");
    expect(facingSide(a, { x: 50, y: 900 })).toBe("bottom");
    const curve = edgeCurve({ id: "e", fromNode: "a", toNode: "b" }, a, b);
    expect(pointOn(curve, 0)).toEqual({ x: 100, y: 30 });
    expect(pointOn(curve, 1)).toEqual({ x: 500, y: 50 });
    expect(curveBetween({ x: 0, y: 0 }, "top", { x: 0, y: 0 }, "top")[1].y).toBe(-30);
  });
  it("snaps to neighbours and otherwise to the grid", () => {
    const near = snapMove(node("a", 103, 207), [node("b", 100, 0)], 5);
    expect(near.dx).toBe(-3);
    expect(near.dy).toBe(3);
    expect(near.guides).toEqual([{ axis: "x", at: 100, from: 0, to: 270 }]);
  });
  it("resizes from each side without turning inside out", () => {
    const b = { x: 0, y: 0, width: 100, height: 100 };
    expect(resizeBox(b, "se", 23, 8, true)).toEqual({ x: 0, y: 0, width: 120, height: 110 });
    expect(resizeBox(b, "nw", 500, 10, true)).toEqual({ x: 60, y: 10, width: 40, height: 90 });
  });
  it("aligns, spreads and orders", () => {
    const nodes = [node("a", 0, 0), node("b", 300, 50), node("c", 110, 0)];
    expect(align(nodes, "right").get("a")).toEqual({ x: 300, y: 0 });
    expect(align(nodes, "spreadX").get("c")).toEqual({ x: 150, y: 0 });
    expect(readingOrder([node("x", 0, 200), node("y", 200, 5), node("z", 0, 0)])).toEqual(["z", "y", "x"]);
    expect(contains({ x: 0, y: 0, width: 10, height: 10 }, { x: 0, y: 0, width: 10, height: 10 })).toBe(true);
  });
});

describe("canvas history", () => {
  it("undoes, redoes and joins a series of small changes", () => {
    const h = new History("a");
    h.push("b", "move", 0);
    h.push("c", "move", 500);
    h.push("d", null, 600);
    expect(h.undo()).toBe("c");
    expect(h.undo()).toBe("a");
    expect(h.canUndo).toBe(false);
    expect(h.redo()).toBe("c");
    h.push("e");
    expect(h.canRedo).toBe(false);
    h.reset("z");
    expect(h.undo()).toBe("z");
  });
});

describe("files of a canvas", () => {
  const meta = { notebookId: "n", format: "markdown" as const, createdAt: 0, updatedAt: 0, trashedAt: null, size: 0, tags: [], aliases: [] };
  it("finds notes and attachments by path", () => {
    const items = new VaultItems({
      folders: [{ id: "f1", notebookId: "n", parentId: "f2", name: "Img" }, { id: "f2", notebookId: "n", parentId: "f1", name: "Loop" }],
      notes: [{ ...meta, id: "1", folderId: null, name: "web", path: "Projects/web" }, { ...meta, id: "2", folderId: null, name: "old", path: "old", trashedAt: 5 }],
      files: [{ id: "3", notebookId: "n", folderId: "f1", name: "a.png", mime: "image/png", size: 1, contentId: "", sha256: "", createdAt: 0, trashedAt: null }],
    });
    expect(items.find("projects/Web.md")).toMatchObject({ type: "note", note: { id: "1" } });
    expect(items.find("Loop/Img/a.png")).toMatchObject({ type: "file" });
    expect(items.find("old.md")).toBeNull();
    expect(items.byRef({ type: "file", id: "3" })?.path).toBe("Loop/Img/a.png");
  });
});
