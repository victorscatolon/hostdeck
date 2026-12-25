/** Moving hosts, databases, remote access, collections and groups in the side bar. */
import type { Group } from "@/ipc/bindings/Group";
import type { GroupScope } from "@/ipc/bindings/GroupScope";
import { useApi } from "@/stores/api";
import { useEntities } from "@/stores/entities";
import { saveCollection } from "./api/collections/actions";
import { placeBefore, type Ordered } from "./order";
import { remoteItems } from "./remote";
import { buildForest, descendants, flatten, scopedGroups } from "./tree";

export interface Movable {
  id: string;
  scope: GroupScope;
  group: boolean;
}
export interface Place {
  where: "into" | "before" | "after";
  /** Group it goes to; `null` is outside every group. */
  parentId: string | null;
  /** Neighbour, for `before` and `after`. */
  beside?: string;
}
/** Row under the pointer. A section is a group without an id. */
export interface Over {
  id: string | null;
  scope: GroupScope;
  group: boolean;
  parentId: string | null;
  /** Height of the pointer in the row, from 0 to 1. */
  at: number;
}

/** Where letting go would put it. `null` refuses. */
export function placeOver(moving: Movable, over: Over, groups: Group[]): Place | null {
  if (over.scope !== moving.scope || (over.id === moving.id && over.group === moving.group)) return null;
  if (moving.group && over.group && over.id && descendants(groups, moving.id).has(over.id)) return null;
  if (over.id === null) return { where: "into", parentId: null };
  // Groups come before the items: only beside its own kind is there an order.
  if (over.group !== moving.group) return over.group ? { where: "into", parentId: over.id } : null;
  const edge = over.group ? 0.28 : 0.5;
  if (over.at < edge) return { where: "before", parentId: over.parentId, beside: over.id };
  if (over.at >= 1 - edge) return { where: "after", parentId: over.parentId, beside: over.id };
  return { where: "into", parentId: over.id };
}

type Item = Ordered & { groupId: string | null };
function itemsOf(scope: GroupScope): Item[] {
  const { lists } = useEntities();
  if (scope === "host") return lists.host;
  if (scope === "database") return lists.dbConnection;
  if (scope === "remote") return remoteItems(lists.remoteDesktop, lists.terminalConnection);
  return scope === "api" ? useApi().collections : [];
}
/** Everything in the same place, in order, including what a search hides. */
function inside({ scope, group }: Movable, parentId: string | null): Ordered[] {
  const forest = buildForest(scopedGroups(useEntities().lists.group, scope), itemsOf(scope));
  const parent = parentId ? flatten(forest.roots).find((n) => n.group.id === parentId) : undefined;
  if (group) return (parent ? parent.children : forest.roots).map((n) => n.group);
  return parent ? parent.items : forest.loose;
}
async function save({ scope, group }: Movable, id: string, change: { parentId?: string | null; sort: number }) {
  const entities = useEntities();
  const { parentId, sort } = change;
  if (group) {
    const old = entities.lists.group.find((g) => g.id === id);
    return old && entities.save("group", { ...old, sort, ...(parentId !== undefined && { parentId }) });
  }
  const patch = { sort, ...(parentId !== undefined && { groupId: parentId }) };
  const host = scope === "host" && entities.hostById.get(id);
  if (host) return entities.save("host", { ...host, ...patch });
  const db = scope === "database" && entities.dbById.get(id);
  if (db) return entities.save("dbConnection", { ...db, ...patch });
  const desktop = scope === "remote" && entities.desktopById.get(id);
  if (desktop) return entities.save("remoteDesktop", { ...desktop, ...patch });
  const connection = scope === "remote" && entities.connectionById.get(id);
  if (connection) return entities.save("terminalConnection", { ...connection, ...patch });
  const collection = scope === "api" && useApi().collectionById.get(id);
  if (collection) return saveCollection({ ...collection, ...patch });
}

export async function moveTo(moving: Movable, { where, parentId, beside }: Place) {
  const there = inside(moving, parentId);
  const from = there.findIndex((x) => x.id === moving.id);
  if (where === "into") {
    // At the end, by name, as a new one.
    if (from < 0) await save(moving, moving.id, { parentId, sort: 0 });
    return;
  }
  const others = there.filter((x) => x.id !== moving.id);
  const at = others.findIndex((x) => x.id === beside) + (where === "after" ? 1 : 0);
  if (from === at) return;
  const changes = placeBefore(others, moving.id, others[at]?.id ?? null);
  for (const { id, sort } of changes) await save(moving, id, id === moving.id ? { parentId, sort } : { sort });
}
/** One place up or down, without leaving the group. */
export async function moveBy(moving: Movable, parentId: string | null, step: 1 | -1) {
  const there = inside(moving, parentId);
  const beside = there[there.findIndex((x) => x.id === moving.id) + step];
  if (beside) await moveTo(moving, { where: step < 0 ? "before" : "after", parentId, beside: beside.id });
}

const ordered = (scope: GroupScope, parentId: string | null) =>
  [true, false].flatMap((group) => {
    const kind = { id: "", scope, group };
    return inside(kind, parentId).filter((x) => x.sort).map((x) => ({ kind, id: x.id }));
  });
export const hasOrder = (scope: GroupScope, parentId: string | null) => ordered(scope, parentId).length > 0;
/** Forgets the order chosen by hand in a group. */
export async function sortByName(scope: GroupScope, parentId: string | null) {
  for (const { kind, id } of ordered(scope, parentId)) await save(kind, id, { sort: 0 });
}
