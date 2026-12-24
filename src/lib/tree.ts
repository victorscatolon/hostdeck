import type { Group } from "@/ipc/bindings/Group";

export interface GroupNode<T> {
  group: Group;
  depth: number;
  /** Nomes do caminho até aqui, inclusive. */
  path: string[];
  children: GroupNode<T>[];
  items: T[];
}
export interface Forest<T> {
  roots: GroupNode<T>[];
  /** Itens sem grupo, ou cujo grupo não existe mais. */
  loose: T[];
}

/**
 * Monta a árvore de grupos. O sync mescla `parentId` por campo, então dois dispositivos podem
 * criar um ciclo: o grupo que fecharia o ciclo vira raiz, e nada some da tela.
 */
export function buildForest<T extends { groupId: string | null }>(groups: Group[], items: T[]): Forest<T> {
  const byId = new Map(groups.map((g) => [g.id, g]));
  const byParent = new Map<string | null, Group[]>();
  const settled = new Set<string>();
  for (const g of [...groups].sort((a, b) => a.sort - b.sort || a.name.localeCompare(b.name))) {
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
  for (const item of items) {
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

/** Remove ramos sem itens (usado durante a busca). */
export const prune = <T>(nodes: GroupNode<T>[]): GroupNode<T>[] =>
  nodes.flatMap((n) => {
    const children = prune(n.children);
    return children.length || n.items.length ? [{ ...n, children }] : [];
  });

export const flatten = <T>(nodes: GroupNode<T>[]): GroupNode<T>[] => nodes.flatMap((n) => [n, ...flatten(n.children)]);

/** Grupos que não podem ser pai de `id`: ele mesmo e os descendentes. */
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
