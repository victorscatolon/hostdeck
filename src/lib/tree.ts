import type { Group } from "@/ipc/bindings/Group";
import type { GroupScope } from "@/ipc/bindings/GroupScope";
import { byOrder, bySort } from "./order";

export interface GroupNode<T> {
  group: Group;
  depth: number;
  /** Names of the path up to here, inclusive. */
  path: string[];
  children: GroupNode<T>[];
  items: T[];
}
export interface Forest<T> {
  roots: GroupNode<T>[];
  /** Items without a group, or whose group no longer exists. */
  loose: T[];
}

/**
 * Builds the group tree. The sync merges `parentId` per field, so two devices can
 * create a cycle: the group that would close the cycle becomes a root, and nothing vanishes.
 * Inside a group, what was ordered by hand comes first; the rest keeps the order of `items`.
 */
export function buildForest<T extends { groupId: string | null; sort?: number }>(groups: Group[], items: T[]): Forest<T> {
  const byId = new Map(groups.map((g) => [g.id, g]));
  const byParent = new Map<string | null, Group[]>();
  const settled = new Set<string>();
  for (const g of [...groups].sort(byOrder)) {
    let parent = g.parentId && byId.has(g.parentId) ? g.parentId : null;
    const seen = new Set([g.id]);
    for (let p = parent; p !== null && !settled.has(p); p = byId.get(p)?.parentId ?? null) {
      if (seen.has(p)) {
        parent = null;
        break;
      }
      seen.add(p);
    }
    if (parent === null) settled.add(g.id);
    byParent.set(parent, [...(byParent.get(parent) ?? []), g]);
  }
  const itemsOf = new Map<string, T[]>();
  const loose: T[] = [];
  for (const item of [...items].sort(bySort)) {
    if (item.groupId && byId.has(item.groupId)) itemsOf.set(item.groupId, [...(itemsOf.get(item.groupId) ?? []), item]);
    else loose.push(item);
  }
  const walk = (parent: string | null, depth: number, path: string[]): GroupNode<T>[] =>
    (byParent.get(parent) ?? []).map((group) => {
      const here = [...path, group.name];
      return { group, depth, path: here, children: walk(group.id, depth + 1, here), items: itemsOf.get(group.id) ?? [] };
    });
  return { roots: walk(null, 0, []), loose };
}

/** Hosts, databases, credentials, API collections and remote access have separate trees. */
export const scopedGroups = (groups: Group[], scope: GroupScope) => groups.filter((g) => g.scope === scope);

/** Removes branches without items (used during the search). */
export const prune = <T>(nodes: GroupNode<T>[]): GroupNode<T>[] =>
  nodes.flatMap((n) => {
    const children = prune(n.children);
    return children.length || n.items.length ? [{ ...n, children }] : [];
  });

export const flatten = <T>(nodes: GroupNode<T>[]): GroupNode<T>[] => nodes.flatMap((n) => [n, ...flatten(n.children)]);

/** Groups that cannot be the parent of `id`: itself and its descendants. */
export function descendants(groups: Group[], id: string): Set<string> {
  const out = new Set([id]);
  let grew = true;
  while (grew) {
    grew = false;
    for (const g of groups) {
      if (g.parentId && out.has(g.parentId) && !out.has(g.id)) {
        out.add(g.id);
        grew = true;
      }
    }
  }
  return out;
}
