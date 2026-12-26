import { CircleAlert, CircleCheck, CircleDashed, CircleDot, CirclePause, CirclePlay, CircleSlash } from "@lucide/vue";
import type { AttentionGroup } from "@/ipc/bindings/AttentionGroup";
import type { ForgeInbox } from "@/ipc/bindings/ForgeInbox";
import type { ForgeKind } from "@/ipc/bindings/ForgeKind";
import type { MergeBlocker } from "@/ipc/bindings/MergeBlocker";
import type { PullDetail } from "@/ipc/bindings/PullDetail";
import type { PullRef } from "@/ipc/bindings/PullRef";
import type { PullSummary } from "@/ipc/bindings/PullSummary";
import type { RunState } from "@/ipc/bindings/RunState";
import { useTabs } from "@/stores/tabs";

export const GROUPS: AttentionGroup[] = ["review", "problem", "reply", "ready"];

/** What each account has in a group, most recent first. */
export function groupInboxes(inboxes: ReadonlyMap<string, ForgeInbox>) {
  const all = [...inboxes].flatMap(([accountId, inbox]) => inbox.items.map((i) => ({ accountId, ...i })));
  return GROUPS.map((group) => ({ group, items: all.filter((i) => i.group === group).sort((a, b) => b.pull.updatedAt - a.pull.updatedAt) })).filter((g) => g.items.length);
}

export const RUN_ICONS = { pending: CircleDashed, running: CircleDot, success: CircleCheck, failed: CircleAlert, canceled: CircleSlash, skipped: CirclePause, manual: CirclePlay };
export const isMoving = (state: RunState | null | undefined) => state === "running" || state === "pending";

/** What time or other people solve. With the rest, the author has something to do first. */
const PASSING: MergeBlocker[] = ["pipelineRunning", "approvals", "changesRequested", "openThreads", "checking"];
/** How the merge can be asked for: now, for when everything is ready, or not at all. */
export function mergeKind({ summary, canMerge, blockers }: PullDetail, autoMerge: boolean): "now" | "later" | null {
  if (summary.state !== "open" || !canMerge) return null;
  if (!blockers.length) return "now";
  return autoMerge && blockers.every((b) => PASSING.includes(b)) ? "later" : null;
}

/** `!12` in GitLab, `#12` in the others. */
export const numberOf = (kind: ForgeKind, number: number) => `${kind === "gitlab" ? "!" : "#"}${number}`;

export const openPull = (accountId: string, { project, number }: PullRef, title = "") => useTabs().open({ kind: "pull", accountId, project, number, title });
export const openPullOf = (accountId: string, pull: PullSummary) => openPull(accountId, pull.reference, pull.title);

/** At most two letters, for who has no picture. */
export const initials = (name: string) => name.trim().split(/\s+/).filter((_, i, all) => i === 0 || i === all.length - 1).map((w) => String.fromCodePoint(w.codePointAt(0) ?? 32).trim().toUpperCase()).join("");
