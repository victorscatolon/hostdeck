import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Group } from "@/ipc/bindings/Group";
import { newDb, newGroup, newHost } from "@/lib/defaults";
import { byOrder, placeBefore, type Ordered } from "@/lib/order";
import { hasOrder, moveBy, moveTo, placeOver, sortByName } from "@/lib/sidebar-order";
import { buildForest } from "@/lib/tree";
import { useEntities } from "@/stores/entities";

const item = (id: string, sort = 0): Ordered => ({ id, name: id, sort });
/** The list after the changes. */
function after(list: Ordered[], id: string, before: string | null) {
  const others = list.filter((x) => x.id !== id).sort(byOrder);
  const changes = new Map(placeBefore(others, id, before).map((c) => [c.id, c.sort]));
  const next = list.map((x) => ({ ...x, sort: changes.get(x.id) ?? x.sort })).sort(byOrder);
  return { ids: next.map((x) => x.id).join(""), saved: changes.size, next };
}

describe("order chosen by hand", () => {
  it("what has none comes after, by name", () => {
    expect([item("b"), item("z", 2), item("a"), item("y", 1)].sort(byOrder).map((x) => x.id)).toEqual(["y", "z", "a", "b"]);
  });
  it("only changes what is above the new place", () => {
    const list = ["a", "b", "c", "d"].map((x) => item(x));
    expect(after(list, "d", "a")).toMatchObject({ ids: "dabc", saved: 1 });
    expect(after(list, "a", "d")).toMatchObject({ ids: "bcad", saved: 3 });
    expect(after(list, "a", null)).toMatchObject({ ids: "bcda", saved: 4 });
    expect(after([item("a", 1), item("b", 2), item("c", 3)], "c", "b")).toMatchObject({ ids: "acb", saved: 1 });
  });
  it("numbers again when nothing fits between two", () => {
    expect(after([item("a", 1), item("b", 1), item("c", 5)], "c", "b").ids).toBe("acb");
    let list = [item("a", 1), item("b", 2), item("c", 3)];
    // Always between the first and the next: the room halves each time.
    for (let i = 0; i < 200; i++) {
      const [first, second, last] = [...list].sort(byOrder).map((x) => x.id);
      const moved = after(list, last, second);
      expect(moved.ids).toBe(first + last + second);
      list = moved.next;
    }
  });
});

describe("side bar", () => {
  let saved: [string, { id: string; name: string }][];
  const group = (id: string, parentId: string | null = null): Group => ({ ...newGroup("host", parentId), id, name: id });
  beforeEach(() => {
    setActivePinia(createPinia());
    saved = [];
    mockIPC((_, a) => {
      const { kind, value } = a as { kind: string; value: { id: string; name: string } };
      saved.push([kind, value]);
      return value;
    });
    const { lists } = useEntities();
    lists.group = [group("g"), group("sub", "g"), group("k")];
    lists.host = ["a", "b", "c"].map((id) => ({ ...newHost(), id, name: id })).concat({ ...newHost(), id: "in", name: "in", groupId: "g" });
    lists.dbConnection = [{ ...newDb(), id: "d", name: "d" }];
  });
  afterEach(clearMocks);
  const host = (id: string) => ({ id, scope: "host" as const, group: false });
  const forest = () => buildForest(useEntities().lists.group, useEntities().lists.host);
  const loose = () => forest().loose.map((h) => h.id).join("");
  const folder = (id: string) => ({ id, scope: "host" as const, group: true });

  it("says where letting go would put it", () => {
    const groups = useEntities().lists.group;
    const over = (o: object) => ({ id: "b", scope: "host" as const, group: false, parentId: null, at: 0.1, ...o });
    expect(placeOver(host("a"), over({}), groups)).toEqual({ where: "before", parentId: null, beside: "b" });
    expect(placeOver(host("a"), over({ at: 0.9 }), groups)).toEqual({ where: "after", parentId: null, beside: "b" });
    expect(placeOver(host("a"), over({ id: "g", group: true }), groups)).toEqual({ where: "into", parentId: "g" });
    expect(placeOver(host("a"), over({ id: null, group: true }), groups)).toEqual({ where: "into", parentId: null });
    // Another kind of thing, itself, and a group inside itself.
    expect(placeOver(host("a"), over({ scope: "database" }), groups)).toBeNull();
    expect(placeOver(host("a"), over({ id: "a" }), groups)).toBeNull();
    expect(placeOver(folder("g"), over({ id: "sub", group: true, parentId: "g", at: 0.5 }), groups)).toBeNull();
    expect(placeOver(folder("k"), over({ id: "g", group: true, at: 0.5 }), groups)).toEqual({ where: "into", parentId: "g" });
    expect(placeOver(folder("k"), over({ id: "g", group: true }), groups)).toEqual({ where: "before", parentId: null, beside: "g" });
  });
  it("orders, moves to a group and goes back to the names", async () => {
    await moveTo(host("c"), { where: "before", parentId: null, beside: "a" });
    expect([loose(), saved.length]).toEqual(["cab", 1]);
    // Already there.
    await moveTo(host("c"), { where: "before", parentId: null, beside: "a" });
    expect(saved).toHaveLength(1);
    await moveTo(host("c"), { where: "into", parentId: "g" });
    expect(useEntities().hostById.get("c")).toMatchObject({ groupId: "g", sort: 0 });
    await moveTo(host("a"), { where: "after", parentId: "g", beside: "c" });
    expect(forest().roots[0].items.map((h) => h.id)).toEqual(["c", "a", "in"]);
    expect([hasOrder("host", "g"), hasOrder("host", null)]).toEqual([true, false]);
    await sortByName("host", "g");
    expect(forest().roots[0].items.map((h) => h.id)).toEqual(["a", "c", "in"]);
  });
  it("moves one place with the keyboard and stops at the ends", async () => {
    await moveBy(host("a"), null, 1);
    expect(loose()).toBe("bac");
    await moveBy(host("b"), null, -1);
    expect(loose()).toBe("bac");
  });
  it("orders and nests groups", async () => {
    await moveTo(folder("k"), { where: "before", parentId: null, beside: "g" });
    expect(forest().roots.map((n) => n.group.id)).toEqual(["k", "g"]);
    await moveTo(folder("k"), { where: "into", parentId: "g" });
    expect(forest().roots.map((n) => [n.group.id, ...n.children.map((c) => c.group.id)])).toEqual([["g", "k", "sub"]]);
  });
});
