import { describe, expect, it } from "vitest";
import type { CellKind } from "@/ipc/bindings/CellKind";
import { buildView, toJsonText, toTsv, type Row } from "@/lib/grid/data";
import { PendingEdits } from "@/lib/grid/edits";
import { Geometry, HEAD_H, ROW_H } from "@/lib/grid/geometry";

const kinds: CellKind[] = ["integer", "text"];
const rows: Row[] = [["9007199254740993", "b"], [null, "á"], ["9007199254740992", "B"], ["-1", null]];

describe("grid view", () => {
  it("does not allocate without sorting or filter", () => expect(buildView(rows, kinds, null, null)).toBeNull());
  it("sorts BIGINT without losing precision, with NULL always last", () => {
    expect([...buildView(rows, kinds, { column: 0, desc: false }, null)!]).toEqual([3, 2, 0, 1]);
    expect([...buildView(rows, kinds, { column: 0, desc: true }, null)!]).toEqual([0, 2, 3, 1]);
  });
  it("filters by exact value, unaccented text and nulls", () => {
    const f = (column: number, op: "equals" | "greater" | "contains" | "isNull" | "notEquals", value = "") => [...(buildView(rows, kinds, null, { column, op, value }) ?? [])];
    expect(f(0, "equals", "9007199254740992")).toEqual([2]);
    expect(f(0, "greater", "9007199254740992")).toEqual([0]);
    expect(f(1, "contains", "a")).toEqual([1]);
    expect(f(-1, "isNull")).toEqual([1, 3]);
    expect(f(0, "notEquals", "-1")).toEqual([0, 1, 2]);
    expect(f(1, "contains")).toEqual([]);
  });
  it("copies with quotes in TSV and raw numbers in JSON", () => {
    expect(toTsv([["a\tb", null, 'x"y']], ["1", "2", "3"])).toBe('1\t2\t3\n"a\tb"\t\t"x""y"');
    expect(toJsonText([["9007199254740993", "01"]], ["id", "t"], ["integer", "integer"])).toBe('[\n  {"id": 9007199254740993, "t": "01"}\n]');
  });
});

describe("geometry", () => {
  const geo = (n: number) => {
    const g = new Geometry();
    g.setColumns([100, 50, 200]);
    g.setRows(n, 8);
    g.viewW = 300;
    g.viewH = 400;
    return g;
  };
  it("returns only visible rows and columns", () => {
    const g = geo(100_000);
    const [first, last] = g.rowRange(24_000);
    expect(first).toBe(1000);
    expect(last - first).toBeLessThanOrEqual(Math.ceil((400 - HEAD_H) / ROW_H) + 1);
    expect(g.colRange(110)).toEqual([1, 2]);
    expect(geo(0).rowRange(0)).toEqual([0, -1]);
  });
  it("reaches the last row even beyond the browser's height limit", () => {
    const g = geo(5_000_000);
    expect(g.scrollH).toBeLessThanOrEqual(12_000_000);
    const end = g.toReal(g.scrollH - g.viewH);
    expect(g.rowRange(end)[1]).toBe(4_999_999);
    expect(g.toReal(g.toScroll(50_000_000))).toBeCloseTo(50_000_000, 0);
  });
  it("identifies header, edge, gutter and cell", () => {
    const g = geo(10);
    expect(g.hit(g.gutter + 101, 5, 0, 0)).toEqual({ area: "resize", row: -1, col: 0 });
    expect(g.hit(g.gutter + 50, 5, 0, 0)).toEqual({ area: "head", row: -1, col: 0 });
    expect(g.hit(5, HEAD_H + 1, 0, 0)).toEqual({ area: "gutter", row: 0, col: -1 });
    expect(g.hit(g.gutter + 120, HEAD_H + ROW_H + 1, 0, 0)).toEqual({ area: "cell", row: 1, col: 1 });
  });
});

describe("pending edits", () => {
  const cols = ["id", "name"];
  const data: Row[] = [["1", "a"], ["2", null], ["3", "c"]];
  it("uses the original key and only the changed columns", () => {
    const e = new PendingEdits();
    e.set(data, 0, 0, "10");
    e.set(data, 1, 1, "");
    e.set(data, 2, 1, "x");
    e.toggleDelete(2);
    e.inserts.push([undefined, null]);
    expect(e.size).toBe(4);
    expect(e.toRowEdits(cols, data, ["id"])).toEqual([
      { type: "delete", key: [{ column: "id", value: "3" }] },
      { type: "update", key: [{ column: "id", value: "1" }], changes: [{ column: "id", value: "10" }] },
      { type: "update", key: [{ column: "id", value: "2" }], changes: [{ column: "name", value: "" }] },
      { type: "insert", values: [{ column: "name", value: null }] },
    ]);
  });
  it("going back to the original value cancels the change", () => {
    const e = new PendingEdits();
    e.set(data, 0, 1, "z");
    e.set(data, 0, 1, "a");
    expect(e.size).toBe(0);
  });
});
