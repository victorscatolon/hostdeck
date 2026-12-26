/** Reads the patch of a file, and says which conversations belong to each of its lines. */
import type { PullFile } from "@/ipc/bindings/PullFile";
import type { PullThread } from "@/ipc/bindings/PullThread";
import type { ThreadPlace } from "@/ipc/bindings/ThreadPlace";

/** A line that did not change has both numbers, and the services need both to find it. */
export type PatchRow = { kind: "hunk"; text: string } | { kind: "same" | "added" | "removed"; old: number | null; now: number | null; text: string };
export type PatchLine = Exclude<PatchRow, { kind: "hunk" }>;

export function patchRows(patch: string): PatchRow[] {
  const rows: PatchRow[] = [];
  let old = 0;
  let now = 0;
  const lines = patch.split("\n");
  if (lines.at(-1) === "") lines.pop();
  for (const raw of lines) {
    const line = raw.replace(/\r$/, "");
    const hunk = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(line);
    if (hunk) {
      old = Number(hunk[1]);
      now = Number(hunk[2]);
      rows.push({ kind: "hunk", text: line });
    } else if (!rows.length || line.startsWith("\\")) {
      // The names before the first block, and "No newline at end of file".
    } else if (line.startsWith("+")) rows.push({ kind: "added", old: null, now: now++, text: line.slice(1) });
    else if (line.startsWith("-")) rows.push({ kind: "removed", old: old++, now: null, text: line.slice(1) });
    else rows.push({ kind: "same", old: old++, now: now++, text: line.slice(1) });
  }
  return rows;
}

const keyOf = (old: number | null, now: number | null) => (now === null ? `-${old}` : `+${now}`);
export const lineKey = (line: PatchLine) => keyOf(line.old, line.now);

const DRAFT = "line";
/** With the text of the line, so that after new commits a draft never goes to other code that took the same number. */
export const draftKey = (path: string, line: PatchLine) => [DRAFT, path, lineKey(line), line.text].join("\n");
export interface LostDraft {
  key: string;
  path: string;
  /** The line it was about. */
  line: string;
  text: string;
}
/** Drafts to show in `path` because their line is gone. Those of a file that left the changes show in any. */
export function lostDrafts(drafts: Record<string, string>, path: string, rows: PatchRow[], paths: string[]): LostDraft[] {
  const here = new Set(rows.flatMap((r) => (r.kind === "hunk" ? [] : [draftKey(path, r)])));
  return Object.entries(drafts).flatMap(([key, text]) => {
    const [kind, from, , line] = key.split("\n");
    if (kind !== DRAFT || !text.trim() || here.has(key)) return [];
    return from === path || !paths.includes(from) ? [{ key, path: from, line, text }] : [];
  });
}

const inFile = (file: PullFile, place: ThreadPlace | null) => !!place && (place.path === file.path || place.path === file.oldPath);
/** Conversations by line, and those whose line is no longer in the patch. */
export function placeThreads(file: PullFile, rows: PatchRow[], threads: PullThread[]) {
  const lines = new Set(rows.flatMap((r) => (r.kind === "hunk" ? [] : [lineKey(r)])));
  const byLine = new Map<string, PullThread[]>();
  const loose: PullThread[] = [];
  for (const thread of threads) {
    if (!inFile(file, thread.place)) continue;
    const key = keyOf(thread.place!.oldLine, thread.place!.newLine);
    if (lines.has(key)) byLine.set(key, [...(byLine.get(key) ?? []), thread]);
    else loose.push(thread);
  }
  return { byLine, loose };
}
export const openThreadsOf = (file: PullFile, threads: PullThread[]) => threads.filter((x) => x.resolvable && !x.resolved && inFile(file, x.place)).length;

const STORE = "portopus.git.viewed";
const MAX_VIEWED = 3000;
/** 53 bits of a text (cyrb53). Only marks what was seen: the name of the project never goes to the disk in the clear. */
function digest(text: string): string {
  let a = 0xdeadbeef;
  let b = 0x41c6ce57;
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    a = Math.imul(a ^ c, 2654435761);
    b = Math.imul(b ^ c, 1597334677);
  }
  a = Math.imul(a ^ (a >>> 16), 2246822507) ^ Math.imul(b ^ (b >>> 13), 3266489909);
  b = Math.imul(b ^ (b >>> 16), 2246822507) ^ Math.imul(a ^ (a >>> 13), 3266489909);
  return (4294967296 * (2097151 & b) + (a >>> 0)).toString(36);
}
/** With the patch in it, a file that changes again is no longer seen. */
export const viewKey = (pull: string, file: PullFile) => digest(`${pull}\n${file.path}\n${file.patch ?? ""}`);
export function readViewed(): string[] {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(STORE) ?? "[]");
    return Array.isArray(saved) ? saved.filter((x) => typeof x === "string") : [];
  } catch {
    return [];
  }
}
export function saveViewed(key: string, seen: boolean): string[] {
  const rest = readViewed().filter((k) => k !== key);
  const next = seen ? [...rest, key].slice(-MAX_VIEWED) : rest;
  localStorage.setItem(STORE, JSON.stringify(next));
  return next;
}
