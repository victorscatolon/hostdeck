import type { FileEntry } from "@/ipc/bindings/FileEntry";
import { includes } from "./fuzzy";

export type FileSort = "name" | "size" | "modified" | "mode";
export const isDir = (e: FileEntry) => e.kind === "dir" || (e.kind === "symlink" && e.targetIsDir);

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

/** Folders always first; ties fall back to the name. */
export function arrange(entries: FileEntry[], opts: { sort: FileSort; desc: boolean; hidden: boolean; filter: string }): FileEntry[] {
  const value = (e: FileEntry) => (opts.sort === "size" ? e.size : opts.sort === "modified" ? (e.modified ?? 0) : (e.mode ?? 0));
  const sign = opts.desc ? -1 : 1;
  return entries
    .filter((e) => (opts.hidden || !e.hidden) && (!opts.filter.trim() || includes(e.name, opts.filter)))
    .sort((a, b) => {
      const dirs = Number(isDir(b)) - Number(isDir(a));
      if (dirs) return dirs;
      const main = opts.sort === "name" ? 0 : value(a) - value(b);
      return sign * (main || collator.compare(a.name, b.name));
    });
}
