/** The files a canvas points to, by path inside the notebook. */
import type { NoteFile } from "@/ipc/bindings/NoteFile";
import type { NoteFolder } from "@/ipc/bindings/NoteFolder";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import type { NotesTree } from "@/ipc/bindings/NotesTree";

export type VaultItem = { type: "note"; path: string; note: NoteMeta } | { type: "file"; path: string; file: NoteFile };
const EXTENSION = { markdown: "md", canvas: "canvas", base: "base" } as const;

export const notePath = (n: NoteMeta) => `${n.path}.${EXTENSION[n.format]}`;
export function filePath(f: NoteFile, folders: ReadonlyMap<string, NoteFolder>): string {
  const parts = [f.name];
  const seen = new Set<string>();
  // A cycle, possible after concurrent moves, ends at the root.
  for (let id = f.folderId; id && !seen.has(id); ) {
    seen.add(id);
    const folder = folders.get(id);
    if (!folder) break;
    parts.unshift(folder.name);
    id = folder.parentId;
  }
  return parts.join("/");
}
const key = (path: string) => path.normalize("NFC").toLowerCase();

/** Everything outside the trash, by path. Exact case first, then ignoring it, as links do. */
export class VaultItems {
  readonly list: VaultItem[];
  private readonly exact = new Map<string, VaultItem>();
  private readonly folded = new Map<string, VaultItem>();
  constructor(tree: NotesTree | undefined) {
    const folders = new Map(tree?.folders.map((f) => [f.id, f]));
    this.list = [
      ...(tree?.notes ?? []).filter((n) => n.trashedAt === null).map((note): VaultItem => ({ type: "note", path: notePath(note), note })),
      ...(tree?.files ?? []).filter((f) => f.trashedAt === null).map((file): VaultItem => ({ type: "file", path: filePath(file, folders), file })),
    ];
    for (const item of this.list) {
      this.exact.set(item.path, item);
      this.folded.set(key(item.path), item);
    }
  }
  find(path: string): VaultItem | null {
    const p = path.replace(/^\/+/, "");
    return this.exact.get(p) ?? this.folded.get(key(p)) ?? null;
  }
  byRef(ref: NoteItemRef): VaultItem | null {
    return this.list.find((i) => i.type === ref.type && (i.type === "note" ? i.note.id : i.file.id) === ref.id) ?? null;
  }
}
