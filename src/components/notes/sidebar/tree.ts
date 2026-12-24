/** Rows of the tree of a notebook. */
import type { NoteFile } from "@/ipc/bindings/NoteFile";
import type { NoteFolder } from "@/ipc/bindings/NoteFolder";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import type { NotesTree } from "@/ipc/bindings/NotesTree";

export const ORDERS = ["nameAsc", "nameDesc", "modifiedDesc", "modifiedAsc", "createdDesc", "createdAsc"] as const;
export type TreeOrder = (typeof ORDERS)[number];

export type TreeRow = { key: string; depth: number; name: string; parent: string | null } & (
  | { type: "folder"; folder: NoteFolder; open: boolean; empty: boolean }
  | { type: "note"; note: NoteMeta }
  | { type: "file"; file: NoteFile }
);
export interface FolderNode {
  folder: NoteFolder;
  children: FolderNode[];
  items: ({ type: "note"; note: NoteMeta } | { type: "file"; file: NoteFile })[];
}

const PREFIX = { note: "n", folder: "f", file: "a" } as const;
export const keyOf = (item: NoteItemRef) => `${PREFIX[item.type]}:${item.id}`;
export function refOf(key: string): NoteItemRef {
  const id = key.slice(2);
  return key.startsWith("n:") ? { type: "note", id } : key.startsWith("f:") ? { type: "folder", id } : { type: "file", id };
}

// One collator is many times faster than `localeCompare` with 10 thousand names.
const { compare } = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

/** Sorted once per change of the tree; opening folders only walks it. Missing parents and cycles go to the root. */
export function buildFolders(tree: NotesTree, order: TreeOrder): FolderNode {
  const nodes = new Map<string, FolderNode>(tree.folders.map((folder) => [folder.id, { folder, children: [], items: [] }]));
  const root: FolderNode = { folder: { id: "", notebookId: "", parentId: null, name: "" }, children: [], items: [] };
  const settled = new Set<string>();
  for (const f of [...tree.folders].sort((a, b) => compare(a.name, b.name) * (order === "nameDesc" ? -1 : 1))) {
    const seen = new Set([f.id]);
    let cycle = false;
    for (let p = f.parentId; p && !settled.has(p) && nodes.has(p); p = nodes.get(p)?.folder.parentId ?? null) {
      if (seen.has(p)) {
        cycle = true;
        break;
      }
      seen.add(p);
    }
    const parent = !cycle && f.parentId ? nodes.get(f.parentId) : undefined;
    if (!parent) settled.add(f.id);
    (parent ?? root).children.push(nodes.get(f.id) as FolderNode);
  }
  const items: { name: string; created: number; modified: number; folderId: string | null; item: FolderNode["items"][number] }[] = [];
  for (const note of tree.notes) if (note.trashedAt === null) items.push({ name: note.name, created: note.createdAt, modified: note.updatedAt, folderId: note.folderId, item: { type: "note", note } });
  for (const file of tree.files) if (file.trashedAt === null) items.push({ name: file.name, created: file.createdAt, modified: file.createdAt, folderId: file.folderId, item: { type: "file", file } });
  const by = order.startsWith("modified") ? "modified" : order.startsWith("created") ? "created" : null;
  const sign = order.endsWith("Desc") ? -1 : 1;
  items.sort((a, b) => (by ? (a[by] - b[by]) * sign || compare(a.name, b.name) : compare(a.name, b.name) * sign));
  for (const { folderId, item } of items) ((folderId && nodes.get(folderId)) || root).items.push(item);
  return root;
}

export function treeRows(root: FolderNode, open: ReadonlySet<string>): TreeRow[] {
  const rows: TreeRow[] = [];
  const walk = (node: FolderNode, depth: number, parent: string | null) => {
    for (const child of node.children) {
      const { folder } = child;
      const key = `f:${folder.id}`;
      const expanded = open.has(folder.id);
      rows.push({ type: "folder", key, depth, name: folder.name, parent, folder, open: expanded, empty: !child.children.length && !child.items.length });
      if (expanded) walk(child, depth + 1, key);
    }
    for (const i of node.items) {
      if (i.type === "note") rows.push({ type: "note", key: `n:${i.note.id}`, depth, name: i.note.name, parent, note: i.note });
      else rows.push({ type: "file", key: `a:${i.file.id}`, depth, name: i.file.name, parent, file: i.file });
    }
  };
  walk(root, 0, null);
  return rows;
}

export interface TagNode {
  /** Full name, such as `server/linux`. */
  name: string;
  label: string;
  count: number;
  children: TagNode[];
}
export function tagTree(tags: { name: string; count: number }[]): TagNode[] {
  const roots: TagNode[] = [];
  const byName = new Map<string, TagNode>();
  const own = new Set(tags.map((t) => t.name.toLowerCase()));
  const node = (name: string): TagNode => {
    const key = name.toLowerCase();
    const known = byName.get(key);
    if (known) return known;
    const cut = name.lastIndexOf("/");
    const made: TagNode = { name, label: name.slice(cut + 1), count: 0, children: [] };
    byName.set(key, made);
    (cut > 0 ? node(name.slice(0, cut)).children : roots).push(made);
    return made;
  };
  for (const { name, count } of tags) node(name).count = count;
  const finish = (list: TagNode[]) => {
    for (const t of list) {
      finish(t.children);
      // A parent that no note uses by itself shows the sum of its children.
      if (!own.has(t.name.toLowerCase())) t.count = t.children.reduce((sum, c) => sum + c.count, 0);
    }
    list.sort((a, b) => compare(a.label, b.label));
  };
  finish(roots);
  return roots;
}
