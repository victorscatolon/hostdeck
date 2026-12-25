/** Rows of the tree of requests. */
import type { ApiExample } from "@/ipc/bindings/ApiExample";
import type { ApiFolder } from "@/ipc/bindings/ApiFolder";
import type { ApiItemRef } from "@/ipc/bindings/ApiItemRef";
import type { ApiRequestMeta } from "@/ipc/bindings/ApiRequestMeta";
import { includes } from "@/lib/fuzzy";

export type TreeRow = { key: string; depth: number; parent: string | null } & (
  | { type: "folder"; folder: ApiFolder; open: boolean; count: number }
  | { type: "request"; request: ApiRequestMeta; open: boolean }
  | { type: "example"; example: ApiExample; requestId: string }
);
export const folderKey = (id: string) => `f:${id}`;
export const requestKey = (id: string) => `r:${id}`;
export const exampleKey = (id: string) => `e:${id}`;

interface Level {
  folders: ApiFolder[];
  requests: ApiRequestMeta[];
}
const bySort = (a: { sort: number; name: string }, b: { sort: number; name: string }) => a.sort - b.sort || a.name.localeCompare(b.name);

/** A folder whose parent does not exist, or that closes a cycle after a merge, goes to the root. */
export function levels(folders: readonly ApiFolder[], requests: readonly ApiRequestMeta[]): Map<string | null, Level> {
  const byId = new Map(folders.map((f) => [f.id, f]));
  const out = new Map<string | null, Level>();
  const at = (id: string | null) => {
    let level = out.get(id);
    if (!level) out.set(id, (level = { folders: [], requests: [] }));
    return level;
  };
  const parents = new Map<string, string | null>();
  for (const f of [...folders].sort(bySort)) {
    let parent = f.parentId !== null && byId.has(f.parentId) ? f.parentId : null;
    for (let p = parent; p !== null; p = parents.get(p) ?? null) if (p === f.id) parent = null;
    parents.set(f.id, parent);
    at(parent).folders.push(f);
  }
  for (const r of [...requests].sort(bySort)) at(r.folderId !== null && byId.has(r.folderId) ? r.folderId : null).requests.push(r);
  return out;
}

export interface TreeOptions {
  open: ReadonlySet<string>;
  filter: string;
  examples: ReadonlyMap<string, readonly ApiExample[]>;
}
export function treeRows(tree: Map<string | null, Level>, { open, filter, examples }: TreeOptions): TreeRow[] {
  const query = filter.trim();
  const rows: TreeRow[] = [];
  const matches = (r: ApiRequestMeta) => includes(`${r.method} ${r.name} ${r.url}`, query);
  /** Returns how many requests there are inside. `all`: the name of a folder above matched. */
  const walk = (id: string | null, depth: number, all: boolean, shown: boolean): number => {
    const level = tree.get(id);
    if (!level) return 0;
    let count = 0;
    const parent = id === null ? null : folderKey(id);
    for (const folder of level.folders) {
      const key = folderKey(folder.id);
      const own = all || (!!query && includes(folder.name, query));
      const isOpen = query ? true : open.has(key);
      const row: TreeRow = { type: "folder", key, depth, parent, folder, open: isOpen, count: 0 };
      const mark = rows.length;
      if (shown) rows.push(row);
      const inside = walk(folder.id, depth + 1, own, shown && isOpen);
      row.count = inside;
      count += inside;
      if (query && !inside && !own) rows.length = mark;
    }
    for (const request of level.requests) {
      if (query && !all && !matches(request)) continue;
      count++;
      if (!shown) continue;
      const key = requestKey(request.id);
      const isOpen = request.examples > 0 && open.has(key);
      rows.push({ type: "request", key, depth, parent, request, open: isOpen });
      if (isOpen) for (const example of examples.get(request.id) ?? []) rows.push({ type: "example", key: exampleKey(example.id), depth: depth + 1, parent: key, example, requestId: request.id });
    }
    return count;
  };
  walk(null, 0, false, true);
  return rows;
}

export const refOf = (row: TreeRow): ApiItemRef | null => (row.type === "folder" ? { type: "folder", id: row.folder.id } : row.type === "request" ? { type: "request", id: row.request.id } : null);

/** Folders above one, from the outside in. */
export function folderPath(folders: readonly ApiFolder[], id: string | null): ApiFolder[] {
  const byId = new Map(folders.map((f) => [f.id, f]));
  const out: ApiFolder[] = [];
  for (let f = byId.get(id ?? ""); f && !out.includes(f); f = byId.get(f.parentId ?? "")) out.unshift(f);
  return out;
}
/** A folder does not go into itself, nor into one that is inside it. */
export const canMoveInto = (folders: readonly ApiFolder[], items: readonly ApiItemRef[], target: string | null) => {
  const above = new Set(folderPath(folders, target).map((f) => f.id));
  return !items.some((i) => i.type === "folder" && above.has(i.id));
};

export type DropPlace = { folderId: string | null; before: ApiItemRef | null };
/** Where an item lands, by the row under the pointer and the height within it (0 to 1). */
export function dropPlace(rows: readonly TreeRow[], index: number, height: number, item: ApiItemRef): DropPlace | null {
  const row = rows[index] as TreeRow | undefined;
  if (!row) return { folderId: null, before: null };
  if (row.type === "example") return null;
  const parent = row.type === "folder" ? row.folder.parentId : row.request.folderId;
  // Folders come first in each level, so order only makes sense among equals.
  const ordered = row.type === item.type;
  if (row.type === "folder" && (!ordered || (height > 0.3 && height < 0.7))) return { folderId: row.folder.id, before: null };
  if (!ordered) return { folderId: parent, before: null };
  if (height < 0.5) return { folderId: parent, before: refOf(row) };
  const next = rows.slice(index + 1).find((r) => r.type === row.type && r.depth === row.depth && r.parent === row.parent);
  return { folderId: parent, before: next ? refOf(next) : null };
}
