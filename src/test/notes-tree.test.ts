import { describe, expect, it } from "vitest";
import type { NoteFolder } from "@/ipc/bindings/NoteFolder";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import { pieces } from "@/components/notes/matches";
import { buildFolders, tagTree, treeRows } from "@/components/notes/sidebar/tree";
import { diffRows, unifiedRows } from "@/lib/notes/diff-rows";
import { linkMention } from "@/lib/notes/mentions";

const folder = (id: string, parentId: string | null = null, name = id): NoteFolder => ({ id, notebookId: "b", parentId, name });
const note = (id: string, folderId: string | null = null, more: Partial<NoteMeta> = {}): NoteMeta => ({ id, notebookId: "b", folderId, name: id, path: id, format: "markdown", createdAt: 0, updatedAt: 0, trashedAt: null, size: 0, tags: [], aliases: [], ...more });
const names = (rows: ReturnType<typeof treeRows>) => rows.map((r) => `${" ".repeat(r.depth)}${r.name}`);

describe("tree of notes", () => {
  it("puts folders first, sorts numbers as numbers and leaves out the trash", () => {
    const tree = { folders: [folder("z"), folder("y", "z")], notes: [note("n10"), note("n2"), note("in", "y"), note("gone", null, { trashedAt: 1 })], files: [] };
    expect(names(treeRows(buildFolders(tree, "nameAsc"), new Set(["z", "y"])))).toEqual(["z", " y", "  in", "n2", "n10"]);
    expect(names(treeRows(buildFolders(tree, "nameDesc"), new Set()))).toEqual(["z", "n10", "n2"]);
  });
  it("sorts by date", () => {
    const tree = { folders: [], notes: [note("a", null, { updatedAt: 1, createdAt: 9 }), note("b", null, { updatedAt: 5, createdAt: 2 })], files: [] };
    expect(names(treeRows(buildFolders(tree, "modifiedDesc"), new Set()))).toEqual(["b", "a"]);
    expect(names(treeRows(buildFolders(tree, "createdDesc"), new Set()))).toEqual(["a", "b"]);
  });
  it("loses nothing with cycles and missing parents", () => {
    const tree = { folders: [folder("a", "b"), folder("b", "a"), folder("c", "nowhere")], notes: [note("n", "b"), note("m", "nowhere")], files: [] };
    const rows = treeRows(buildFolders(tree, "nameAsc"), new Set(["a", "b", "c"]));
    expect(rows.map((r) => r.name).sort()).toEqual(["a", "b", "c", "m", "n"]);
  });
  it("handles ten thousand notes quickly", () => {
    const tree = { folders: Array.from({ length: 500 }, (_, i) => folder(`f${i}`, i > 20 ? `f${i % 20}` : null)), notes: Array.from({ length: 10_000 }, (_, i) => note(`n${i}`, `f${i % 500}`)), files: [] };
    const from = performance.now();
    expect(treeRows(buildFolders(tree, "nameAsc"), new Set(tree.folders.map((f) => f.id)))).toHaveLength(10_500);
    expect(performance.now() - from).toBeLessThan(1000);
  });
});

describe("tags", () => {
  it("nests by the bar and sums parents that no note uses", () => {
    const [server, single] = tagTree([{ name: "server/linux", count: 3 }, { name: "server/bsd", count: 1 }, { name: "work", count: 2 }]);
    expect([server.name, server.count, server.children.map((c) => c.label)]).toEqual(["server", 4, ["bsd", "linux"]]);
    expect(single.count).toBe(2);
    expect(tagTree([{ name: "a", count: 5 }, { name: "a/b", count: 2 }])[0].count).toBe(5);
  });
});

describe("matches", () => {
  it("highlights the ranges and cuts long lines around the first", () => {
    expect(pieces({ line: 1, text: "see nginx here", ranges: [[4, 9]] })).toEqual([{ text: "see ", hit: false }, { text: "nginx", hit: true }, { text: " here", hit: false }]);
    const long = pieces({ line: 1, text: `${"x".repeat(500)}hit${"y".repeat(500)}`, ranges: [[500, 503]] });
    expect(long.find((p) => p.hit)?.text).toBe("hit");
    expect(long.map((p) => p.text).join("").length).toBeLessThan(230);
  });
  it("links a mention only if the line is still there", () => {
    const m = { line: 2, text: "restart Nginx now", ranges: [[8, 13]] as [number, number][] };
    expect(linkMention("a\n  restart Nginx now", m, "nginx")).toBe("a\n  restart [[nginx|Nginx]] now");
    expect(linkMention("a\nrestart Nginx now", m, "Nginx")).toBe("a\nrestart [[Nginx]] now");
    expect(linkMention("a\n| restart Nginx now |", m, "nginx")).toBe("a\n| restart [[nginx\\|Nginx]] now |");
    expect(linkMention("a\nother", m, "nginx")).toBeNull();
    expect(linkMention("a", m, "nginx")).toBeNull();
  });
});

describe("comparison of versions", () => {
  const old = Array.from({ length: 20 }, (_, i) => `l${i}`).join("\n");
  it("shows the changes with some context", () => {
    const rows = diffRows(old, old.replace("l10", "new\nmore"));
    expect(rows[0]).toEqual({ kind: "skip", count: 7 });
    expect(rows.filter((r) => r.kind === "change")).toEqual([
      { kind: "change", old: { no: 11, text: "l10" }, now: { no: 11, text: "new" } },
      { kind: "change", old: null, now: { no: 12, text: "more" } },
    ]);
    expect(rows.at(-1)).toEqual({ kind: "skip", count: 6 });
    expect(rows.reduce((n, r) => n + (r.kind === "skip" ? r.count : r.old ? 1 : 0), 0)).toBe(20);
  });
  it("puts removed lines before added ones in a single column", () => {
    const rows = unifiedRows(diffRows("a\nb", "c\nd"));
    expect(rows.map((r) => (r.kind === "skip" ? "" : (r.old ?? r.now)?.text))).toEqual(["a", "b", "c", "d"]);
  });
  it("is empty for equal texts, whatever the line ending", () => expect(diffRows("a\r\nb", "a\nb")).toEqual([]));
});
