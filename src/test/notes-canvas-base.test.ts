import { describe, expect, it } from "vitest";
import type { BaseRow } from "@/ipc/bindings/BaseRow";
import type { BaseValue } from "@/ipc/bindings/BaseValue";
import { BaseFile, parseCondition, writeCondition } from "@/lib/notes/base/edit";
import { setProperty } from "@/lib/notes/base/property";
import { cellKind, parseCover, parseLink, sortRows, valueText } from "@/lib/notes/base/values";
import { windowOf } from "@/lib/notes/base/virtual";

const SOURCE = `# Everything about projects
filters:
  and:
    - file.hasTag("project") # only these
    - or:
        - a == 1
        - b == 2
formulas:
  late: due < today()
future: {x: 1}
views:
  - type: table
    name: Main
    order:
      - file.name
      - note.status # state
      - "priority"
    sort:
      - property: priority
        direction: DESC
    columnSize:
      note.status: 120
  - type: map
    name: Places
`;
const open = (s = SOURCE) => BaseFile.parse(s)!;
const changed = (a: string, b: string) => {
  const [x, y] = [a.split("\n"), b.split("\n")];
  return { removed: x.filter((l) => !y.includes(l)), added: y.filter((l) => !x.includes(l)) };
};

describe("visual editor of bases", () => {
  it("does not change what it does not touch", () => {
    expect(open().toString()).toBe(SOURCE);
    const tight = "views:\n- type: table\n  name: A\n  order:\n  - file.name\n";
    expect(open(tight).toString()).toBe(tight);
  });
  it("reads the common parts", () => {
    const f = open();
    expect(f.columns(0)).toEqual(["file.name", "note.status", "note.priority"]);
    expect(f.sorting(0)).toEqual([{ property: "note.priority", desc: true }]);
    expect(f.formulas).toEqual(["late"]);
    expect(f.filters(null)).toMatchObject({ mode: "and", conditions: [{ kind: "rule", op: "hasTag", value: "project" }, { kind: "nested", at: 1 }] });
    expect(f.filters(0)).toEqual({ mode: "and", conditions: [] });
  });
  it("changes columns, keeping comments", () => {
    const f = open();
    f.setColumns(0, ["note.status", "file.name", "note.due"]);
    expect(changed(SOURCE, f.toString())).toEqual({ removed: ['      - "priority"'], added: ["      - due"] });
  });
  it("adds a condition next to a nested group", () => {
    const f = open();
    const { conditions } = f.filters(null);
    f.setFilters(null, "and", [...conditions, { kind: "rule", property: "note.my prop", op: "gte", value: "3", quoted: false }]);
    expect(changed(SOURCE, f.toString())).toEqual({ removed: [], added: ['    - note["my prop"] >= 3'] });
    f.setFilters(null, "or", conditions);
    expect(changed(SOURCE, f.toString())).toEqual({ removed: ["  and:"], added: ["  or:"] });
  });
  it("creates filters, order and groups where there were none", () => {
    const f = open("");
    f.setFilters(null, "and", [{ kind: "rule", property: "note.status", op: "is", value: "open", quoted: true }]);
    f.setSort(0, [{ property: "note.due", desc: false }]);
    f.setGroup(0, { property: "file.folder", desc: true });
    f.addView("cards", "Cards");
    f.setView(1, "image", "note.cover");
    expect(f.toString()).toBe(`filters:
  and:
    - status == "open"
views:
  - type: table
    name: Table
    sort:
      - property: due
        direction: ASC
    groupBy:
      property: file.folder
      direction: DESC
  - type: cards
    name: Cards
    image: note.cover
`);
    f.setFilters(null, "and", []);
    f.removeView(0);
    expect(f.toString()).toBe("views:\n  - type: cards\n    name: Cards\n    image: note.cover\n");
  });
  it("leaves `not` and invalid files to the source", () => {
    const not = "filters:\n  not:\n    - a == 1\n";
    const f = open(not);
    expect(f.filters(null).mode).toBeNull();
    f.setFilters(null, "and", []);
    expect(f.toString()).toBe(not);
    for (const bad of ["a: [", "- x", "views: 3", "views:\n  - 1"]) expect(BaseFile.parse(bad), bad).toBeNull();
  });
  it("reads and writes conditions both ways", () => {
    for (const text of ['status == "open"', "n >= 3", "done == true", '!tags.contains("x")', "due.isEmpty()", "!note[\"a b\"].isEmpty()", 'file.inFolder("A/B")', '!file.inFolder("T")', '!file.hasTag("x")', 'name.startsWith("x")', 'code == "007"']) {
      const c = parseCondition(text);
      expect(c.kind, text).toBe("rule");
      expect(writeCondition(c)).toBe(text);
    }
    for (const text of ["due < today()", "a == b", "a == 1 && b == 2", 'file.hasTag("a", "b")']) expect(parseCondition(text)).toEqual({ kind: "expression", text });
  });
});

describe("property of a note", () => {
  const NOTE = "---\n# mine\ntitle: 'A: b'   # keep\ntags:\n- x\nstatus: open\nempty:\nlong: |\n  one\n  two\nlast: 1\n---\nBody\n---\n";
  it("changes only the value", () => {
    expect(setProperty(NOTE, "status", "done")).toBe(NOTE.replace("status: open", "status: done"));
    expect(setProperty(NOTE, "title", "x #1: y")).toBe(NOTE.replace("'A: b'", '"x #1: y"'));
    expect(setProperty(NOTE, "empty", 3)).toBe(NOTE.replace("empty:", "empty: 3"));
    expect(setProperty(NOTE, "last", null)).toBe(NOTE.replace("last: 1", "last:"));
    expect(setProperty(NOTE, "long", "x\ny")).toBe(NOTE.replace("|\n  one\n  two", '"x\\ny"'));
    expect(setProperty(NOTE, "Status", true)).toBe(NOTE.replace("status: open", "status: true"));
  });
  it("adds a property, and the properties themselves", () => {
    expect(setProperty(NOTE, "due", "2026-01-02")).toBe(NOTE.replace("last: 1\n", "last: 1\ndue: 2026-01-02\n"));
    expect(setProperty("Body", "a", "5")).toBe('---\na: "5"\n---\nBody');
    expect(setProperty("---\n---\nBody", "a", 5)).toBe("---\na: 5\n---\nBody");
    expect(setProperty("---\r\na: 1\r\n---\r\nB", "b", 2)).toBe("---\r\na: 1\r\nb: 2\r\n---\r\nB");
    expect(setProperty("--- not yaml\n", "a", 1)).toBe("---\na: 1\n---\n--- not yaml\n");
  });
  it("refuses what it could damage", () => {
    expect(setProperty(NOTE, "tags", "y")).toBeNull();
    expect(setProperty("---\na: [\n---\n", "b", 1)).toBeNull();
    expect(setProperty("---\n{a: 1}\n---\n", "b", 1)).toBeNull();
  });
});

describe("values of a base", () => {
  const row = (name: string, value: BaseValue, path = `${name}.md`): BaseRow => ({ item: { type: "note", id: name }, path, values: [value], cover: null });
  it("sorts by type, with the empty ones last", () => {
    const rows = [row("a", { type: "null" }), row("b", { type: "number", value: 10 }), row("c", { type: "number", value: 9 })];
    const names = (desc: boolean) => sortRows(rows, [{ id: "note.n", label: "n", summary: null }], { column: "note.n", desc }).map((r) => r.path[0]);
    expect(names(false)).toEqual(["c", "b", "a"]);
    expect(names(true)).toEqual(["b", "c", "a"]);
  });
  it("chooses how to edit a cell", () => {
    expect(cellKind(row("a", { type: "null" }), "note.x", { type: "null" }, undefined, { type: "bool", value: true })).toBe("checkbox");
    expect(cellKind(row("a", { type: "null" }), "note.x", { type: "null" }, "date", undefined)).toBe("date");
    expect(cellKind(row("a", { type: "null" }), "note.x", { type: "list", value: [] }, undefined, undefined)).toBeNull();
    expect(cellKind(row("a", { type: "null" }), "file.name", { type: "text", value: "" }, undefined, undefined)).toBeNull();
    expect(cellKind(row("a", { type: "null" }, "a.canvas"), "note.x", { type: "null" }, undefined, undefined)).toBeNull();
  });
  it("reads links and covers, never addresses", () => {
    expect(parseLink("[[A/B#C|Name]]")).toEqual({ target: "A/B#C", label: "Name" });
    expect(valueText({ type: "list", value: [{ type: "link", value: "[[A]]" }, { type: "number", value: 2 }] })).toBe("A, 2");
    expect(parseCover("![[img/a.png|100]]")).toEqual({ type: "file", target: "img/a.png" });
    expect(parseCover("#aabbcc")).toEqual({ type: "color", color: "#aabbcc" });
    for (const url of ["https://x.y/a.png", "//x.y/a.png", "javascript:x", "\\\\host\\a.png", "data:image/png;base64,"]) expect(parseCover(url).type, url).toBe("remote");
  });
  it("draws only the visible window", () => {
    const offsets = [0, 10, 20, 30, 40];
    expect(windowOf(offsets, 12, 10, 0)).toEqual([1, 3]);
    expect(windowOf(offsets, 0, 1000, 0)).toEqual([0, 4]);
    expect(windowOf([0], 0, 100, 50)).toEqual([0, 0]);
  });
});
