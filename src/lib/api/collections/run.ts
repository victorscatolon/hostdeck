/** What the runner chooses and shows. */
import type { ApiFolder } from "@/ipc/bindings/ApiFolder";
import type { ApiRequestMeta } from "@/ipc/bindings/ApiRequestMeta";
import type { ApiRunItem } from "@/ipc/bindings/ApiRunItem";
import type { ApiRunStep } from "@/ipc/bindings/ApiRunStep";
import type { ApiTree } from "@/ipc/bindings/ApiTree";
import { folderPath, levels } from "../tree";

export interface RunRow {
  id: string;
  request: ApiRequestMeta;
  /** "Folder / Subfolder" */
  folder: string;
  on: boolean;
}
/** Requests in the order of the tree. Conversations have no end, so they do not run. */
export function runRows(tree: Pick<ApiTree, "folders" | "requests">, items: readonly ApiRunItem[]): RunRow[] {
  const byParent = levels(tree.folders, tree.requests.filter((r) => r.kind === "http"));
  const chosen = new Set(items.map((i) => i.id));
  const out: RunRow[] = [];
  const walk = (folderId: string | null, inside: boolean) => {
    const level = byParent.get(folderId);
    if (!level) return;
    for (const f of level.folders) walk(f.id, inside || chosen.has(f.id));
    const folder = folderPath(tree.folders, folderId).map((f: ApiFolder) => f.name).join(" / ");
    for (const request of level.requests) out.push({ id: request.id, request, folder, on: !items.length || inside || chosen.has(request.id) });
  };
  walk(null, false);
  // A choice made of requests alone also carries the order the user gave them.
  if (!items.length || items.some((i) => i.folder)) return out;
  const place = new Map(items.map((i, at) => [i.id, at]));
  return [...out.filter((r) => r.on).sort((a, b) => place.get(a.id)! - place.get(b.id)!), ...out.filter((r) => !r.on)];
}
/** What to keep of the choice: nothing when it is the whole collection in its own order. */
export function chosenItems(rows: readonly RunRow[], natural: readonly RunRow[]): ApiRunItem[] {
  if (rows.length === natural.length && rows.every((r, i) => r.on && r.id === natural[i].id)) return [];
  return rows.filter((r) => r.on).map((r) => ({ id: r.id, folder: false }));
}
/** After the tree changed: keeps the choice and the order, and adds what is new at the end, turned off. */
export function mergeRows(before: readonly RunRow[], now: readonly RunRow[]): RunRow[] {
  const byId = new Map(now.map((r) => [r.id, r]));
  const kept = before.flatMap((r) => (byId.has(r.id) ? [{ ...byId.get(r.id)!, on: r.on }] : []));
  const known = new Set(kept.map((r) => r.id));
  return [...kept, ...now.filter((r) => !known.has(r.id)).map((r) => ({ ...r, on: false }))];
}
export function moveRow(rows: readonly RunRow[], from: number, to: number): RunRow[] {
  if (from === to || from < 0 || to < 0 || from >= rows.length || to >= rows.length) return [...rows];
  const next = [...rows];
  next.splice(to, 0, ...next.splice(from, 1));
  return next;
}

export type StepState = "passed" | "failed" | "error" | "skipped" | "plain";
/** `plain` answered and has no tests. */
export function stepState({ result }: ApiRunStep): StepState {
  if (result.failure || result.scriptErrors.length) return "error";
  if (result.skipped) return "skipped";
  if (result.tests.some((t) => t.status === "failed")) return "failed";
  return result.tests.some((t) => t.status === "passed") ? "passed" : "plain";
}
export const isBad = (step: ApiRunStep) => ["failed", "error"].includes(stepState(step));
export interface RunTotals {
  requests: number;
  passed: number;
  failed: number;
  errors: number;
}
export function totalsOf(steps: readonly ApiRunStep[]): RunTotals {
  const out = { requests: steps.length, passed: 0, failed: 0, errors: 0 };
  for (const s of steps) {
    if (stepState(s) === "error") out.errors++;
    for (const t of s.result.tests) if (t.status !== "skipped") out[t.status]++;
  }
  return out;
}
