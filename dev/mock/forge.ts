import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { ForgeCapabilities } from "@/ipc/bindings/ForgeCapabilities";
import type { ForgeInbox } from "@/ipc/bindings/ForgeInbox";
import type { ForgeTest } from "@/ipc/bindings/ForgeTest";
import type { ForgeUser } from "@/ipc/bindings/ForgeUser";
import type { JobAction } from "@/ipc/bindings/JobAction";
import type { JobLog } from "@/ipc/bindings/JobLog";
import type { Pipeline } from "@/ipc/bindings/Pipeline";
import type { PipelineRef } from "@/ipc/bindings/PipelineRef";
import type { PullAction } from "@/ipc/bindings/PullAction";
import type { PullDetail } from "@/ipc/bindings/PullDetail";
import type { PullDiff } from "@/ipc/bindings/PullDiff";
import type { PullFilter } from "@/ipc/bindings/PullFilter";
import type { PullPage } from "@/ipc/bindings/PullPage";
import type { PullRef } from "@/ipc/bindings/PullRef";
import type { PullSummary } from "@/ipc/bindings/PullSummary";
import type { PullThread } from "@/ipc/bindings/PullThread";
import type { RunState } from "@/ipc/bindings/RunState";

const HOUR = 3_600_000;
const user = (username: string, name: string): ForgeUser => ({ username, name, avatarUrl: null });
const ME = user("ana", "Ana Lima");
const CARLOS = user("carlos", "Carlos Menezes");
const FERNANDA = user("fernanda", "Fernanda Rocha");

export const forgeAccounts = (): ForgeAccount[] => [
  {
    id: "forge-1", name: "Larkspur", kind: "gitlab", url: "https://git.larkspur.example", hostId: null, secretId: "forge-token", caCertPath: null,
    allowPlainHttp: false, color: null, tokenExpiresOn: null, notifyReviews: true, notifyPipelines: true, notifyComments: true,
  },
];

function pull(number: number, title: string, hoursAgo: number, change: Partial<PullSummary>): PullSummary {
  const project = "platform/storefront";
  return {
    reference: { project, number }, title, url: `https://git.larkspur.example/${project}/-/merge_requests/${number}`, state: "open", draft: false,
    author: ME, createdAt: Date.now() - (hoursAgo + 20) * HOUR, updatedAt: Date.now() - hoursAgo * HOUR, sourceBranch: `feature/${number}`,
    targetBranch: "main", headSha: `${number}`.repeat(10).slice(0, 40), labels: [], reviewers: [{ user: CARLOS, state: "pending" }],
    pipeline: "success", conflicts: false, approved: false, mergeable: false, comments: 0, openThreads: 0, myReview: null, outdatedReview: false,
    waitingReply: false, ...change,
  };
}
const asked = { author: CARLOS, reviewers: [{ user: ME, state: "pending" as const }], myReview: "pending" as const };
const PULLS: PullSummary[] = [
  pull(418, "Cache the product search", 1, { ...asked, comments: 3, openThreads: 1, labels: [{ name: "backend", color: "#428bca" }] }),
  pull(415, "Upgrade the payment client", 5, { ...asked, author: FERNANDA, pipeline: "running" }),
  pull(412, "Retry failed webhooks", 2, { pipeline: "failed", comments: 2 }),
  pull(409, "Split the checkout form", 8, { waitingReply: true, comments: 5, openThreads: 2 }),
  pull(401, "Remove the old coupon rules", 26, { approved: true, mergeable: true, reviewers: [{ user: CARLOS, state: "approved" }] }),
  pull(398, "Try a new image format", 70, { draft: true, pipeline: null }),
];
const GROUPS: [number, ForgeInbox["items"][number]["group"]][] = [[418, "review"], [415, "review"], [412, "problem"], [409, "reply"], [401, "ready"]];
const byNumber = (n: number) => PULLS.find((p) => p.reference.number === n);

const STAGES: [string, [string, RunState][]][] = [
  ["build", [["compile", "success"], ["assets", "success"]]],
  ["test", [["unit", "success"], ["integration", "failed"]]],
  ["deploy", [["staging", "manual"]]],
];

/** Git accounts with sample data. Nothing is asked to a real service. */
export function forgeMock(fail: (code: "notFound", message: string) => never) {
  const find = (ref: PullRef) => byNumber(ref.number) ?? fail("notFound", "pull not found");
  const said = new Map<number, PullThread[]>();
  const done = new Map<number, Partial<PullDetail>>();
  const jobStates = new Map<string, RunState>();
  const threadsOf = (ref: PullRef): PullThread[] => {
      const { openThreads, createdAt } = find(ref);
      const kept = said.get(ref.number);
      if (kept) return kept;
      const first: PullThread[] = [
        { id: "t0", resolvable: false, resolved: false, canReply: true, place: null, comments: [{ id: "c0", author: CARLOS, body: "added 2 commits", createdAt, edited: false, system: true }] },
        {
          id: "t1", resolvable: true, resolved: openThreads === 0, canReply: true, place: { path: "src/search/cache.ts", oldLine: null, newLine: 42 },
          comments: [{ id: "c1", author: FERNANDA, body: "Should this expire with the price list?", createdAt: createdAt + HOUR, edited: false, system: false }],
        },
      ];
      said.set(ref.number, first);
      return first;
    };
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const commands: Record<string, (a: any) => unknown> = {
    forge_capabilities: (): ForgeCapabilities => ({ requestChanges: true, autoMerge: true, resolveThreads: true, manualJobs: true, cancelJobs: true, rotateToken: true }),
    forge_test: (): ForgeTest => ({ user: ME, version: "18.2.0-ee", tokenExpiresOn: null, scopes: ["api"], missingScopes: [] }),
    forge_inbox: (): ForgeInbox => ({
      items: GROUPS.flatMap(([number, group]) => {
        const found = byNumber(number);
        return found ? [{ group, pull: found }] : [];
      }),
      mentions: [{
        id: "m1", target: "issue", project: "platform/storefront", number: 77, title: "Search is slow on mobile",
        url: "https://git.larkspur.example/platform/storefront/-/issues/77", author: FERNANDA, createdAt: Date.now() - 3 * HOUR,
      }],
      mentionsError: null,
    }),
    forge_pulls: ({ filter }: { filter: PullFilter }): PullPage => ({
      items: PULLS.filter((p) => filter.state === p.state && p.title.toLowerCase().includes(filter.text.toLowerCase())
        && (filter.role === "any" || (filter.role === "reviewer" ? p.myReview !== null : p.author === ME))),
      next: null,
    }),
    forge_pull: ({ pull: ref }: { pull: PullRef }): PullDetail => {
      const summary = find(ref);
      return {
        summary, body: "## What changes\n\nShorter answers for the most common searches.\n\n- [x] Tests\n- [ ] Release note", assignees: [summary.author],
        approvedBy: summary.approved ? [CARLOS] : [], approvalsRequired: 1, approvalsLeft: summary.approved ? 0 : 1, iApproved: false,
        canApprove: summary.author !== ME, canMerge: true, passwordToApprove: false, blockers: summary.approved ? [] : ["approvals"],
        pipeline: summary.pipeline && { project: "12", id: String(ref.number * 10) }, squash: false, squashRule: "optional", removeBranch: true, autoMerge: false, changedFiles: 4, ...done.get(ref.number),
      };
    },
    // A copy, as what comes from the core.
    forge_threads: ({ pull: ref }: { pull: PullRef }) => structuredClone(threadsOf(ref)),
    forge_diff: ({ pull: ref }: { pull: PullRef }): PullDiff => ({
      baseSha: "base", startSha: "base", headSha: find(ref).headSha, truncated: false,
      files: [
        { path: "src/search/cache.ts", oldPath: "src/search/cache.ts", change: "modified", additions: 3, deletions: 1, patch: "@@ -39,5 +39,7 @@ export class Cache {\n   get(key: string) {\n-    return this.items.get(key);\n+    const found = this.items.get(key);\n+    if (found && found.until < Date.now()) this.items.delete(key);\n+    return found?.value;\n   }\n \n   clear() {\n" },
        { path: "src/search/index.ts", oldPath: "src/search.ts", change: "renamed", additions: 0, deletions: 0, patch: "" },
        { path: "public/search.png", oldPath: "public/search.png", change: "added", additions: 0, deletions: 0, patch: null },
      ],
    }),
    forge_act: ({ pull: ref, action }: { pull: PullRef; action: PullAction }): null => {
      const summary = find(ref);
      const threads = threadsOf(ref);
      const comment = (body: string) => ({ id: `c${Date.now()}`, author: ME, body, createdAt: Date.now(), edited: false, system: false });
      const change = (more: Partial<PullDetail>) => done.set(ref.number, { ...done.get(ref.number), ...more });
      const thread = "thread" in action ? (threads.find((t) => t.id === action.thread) ?? fail("notFound", "thread not found")) : null;
      if (action.type === "commentLine") threads.push({ id: `t${Date.now()}`, resolvable: true, resolved: false, canReply: true, place: { path: action.path, oldLine: action.oldLine, newLine: action.newLine }, comments: [comment(action.body)] });
      else if (action.type === "comment") threads.push({ id: `t${Date.now()}`, resolvable: false, resolved: false, canReply: true, place: null, comments: [comment(action.body)] });
      else if (action.type === "reply") thread?.comments.push(comment(action.body));
      else if (action.type === "resolve") Object.assign(thread ?? {}, { resolved: action.resolved });
      else if (action.type === "approve") change({ iApproved: true, approvedBy: [ME], approvalsLeft: 0, blockers: [] });
      else if (action.type === "unapprove") change({ iApproved: false, approvedBy: [], approvalsLeft: 1, blockers: ["approvals"] });
      else if (action.type === "requestChanges") summary.myReview = "changesRequested";
      else if (action.type === "cancelAutoMerge") change({ autoMerge: false });
      else if (action.type === "setOpen") summary.state = action.open ? "open" : "closed";
      else if (action.type === "setDraft") summary.draft = action.draft;
      else if (action.whenReady) change({ autoMerge: true });
      else summary.state = "merged";
      return null;
    },
    forge_run_job: ({ job, action }: { job: string; action: JobAction }): null => {
      jobStates.set(job, action === "cancel" ? "canceled" : "running");
      return null;
    },
    forge_pipeline: ({ pipeline: reference }: { pipeline: PipelineRef }): Pipeline => {
      const state = byNumber(Number(reference.id) / 10)?.pipeline ?? "success";
      return {
        reference, state, branch: "feature", sha: "4f2a91c", url: "https://git.larkspur.example/pipelines/1", createdAt: Date.now() - HOUR, durationSecs: 312,
        stages: STAGES.map(([name, jobs], s) => {
          const real = jobs.map(([job, own], j) => ({
            id: `${s}${j}`, name: job, state: jobStates.get(`${s}${j}`) ?? (own === "failed" ? state : own), allowFailure: false, url: "", startedAt: Date.now() - HOUR, durationSecs: 40 + 35 * j, child: null,
          }));
          return { name, state: real.at(-1)?.state ?? "success", jobs: real };
        }),
      };
    },
    forge_job_log: (): JobLog => ({ text: "$ pnpm test\n\n 212 passed\n 1 failed\n\nExpected 200, received 504\nERROR: Job failed: exit code 1\n", truncated: false }),
  };
  return commands;
}
