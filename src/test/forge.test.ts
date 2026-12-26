/* eslint-disable @typescript-eslint/only-throw-error, @typescript-eslint/prefer-promise-reject-errors -- the format of the errors of the core */
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { effectScope } from "vue";
import type { AttentionGroup } from "@/ipc/bindings/AttentionGroup";
import type { ForgeInbox } from "@/ipc/bindings/ForgeInbox";
import type { MergeBlocker } from "@/ipc/bindings/MergeBlocker";
import type { PullDetail } from "@/ipc/bindings/PullDetail";
import type { PullFile } from "@/ipc/bindings/PullFile";
import type { PullSummary } from "@/ipc/bindings/PullSummary";
import type { PullThread } from "@/ipc/bindings/PullThread";
import { healthOf, newAccount, sendsInClear, tidyAccount, tokenPage, tutorial } from "@/lib/forge/accounts";
import { patchRows, placeThreads, saveViewed, viewKey } from "@/lib/forge/diff";
import { useLoad } from "@/lib/forge/load";
import { groupInboxes, initials, mergeKind, numberOf } from "@/lib/forge/pulls";
import { changeOf, titleFrom } from "@/lib/forge/projects";
import { newsOf } from "@/lib/forge/notices";
import { useEntities } from "@/stores/entities";
import { useForge } from "@/stores/forge";
import { useVault } from "@/stores/vault";

const pull = (number: number, updatedAt: number) => ({ reference: { project: "g/p", number }, updatedAt }) as PullSummary;
const inbox = (...items: [AttentionGroup, number, number][]): ForgeInbox => ({ me: "ana", mine: [], items: items.map(([group, n, at]) => ({ group, pull: pull(n, at) })), mentions: [], mentionsError: null });
const fail = (code: string) => ({ code, message: "x", detail: null });

describe("git accounts", () => {
  it("open the token page of the server of the account", () => {
    expect(tokenPage("gitlab", " https://git.example/base/ ")).toBe("https://git.example/base/-/user_settings/personal_access_tokens?name=Hostdeck&scopes=api");
    expect(tokenPage("gitlab", "git.example")).toBeNull();
  });
  it("explain both tokens of GitHub, without a page while the address is wrong", () => {
    const { ways, problems } = tutorial("github", "https://github.com/");
    expect(ways.map((w) => w.url?.split("?")[0])).toEqual(["https://github.com/settings/tokens/new", "https://github.com/settings/personal-access-tokens/new"]);
    expect(problems).toHaveLength(5);
    expect(tutorial("github", "github.com").ways.every((w) => w.url === null)).toBe(true);
    expect([...ways.flatMap((w) => w.steps), ...problems.map((p) => p.then)].filter((s) => /forge\.|[{}]/.test(s))).toEqual([]);
  });
  it("tell the permissions that Gitea asks for one by one", () => {
    const { ways, problems } = tutorial("gitea", "https://git.example/base/");
    expect(ways.map((w) => w.url)).toEqual(["https://git.example/base/user/settings/applications"]);
    expect(ways[0].steps).toHaveLength(6);
    expect(ways[0].steps.join(" ")).toContain("notification");
    expect(problems.some((p) => p.then.includes("write:repository"))).toBe(true);
  });
  it("warn only when the token would really travel in the open", () => {
    const at = (url: string, hostId: string | null = null) => sendsInClear({ ...newAccount(), url, hostId });
    expect([at("http://git.example"), at("https://git.example"), at("http://localhost:3000"), at("http://git.example", "h1")]).toEqual([true, false, false, false]);
  });
  it("are saved without what was typed around the address", () => {
    expect(tidyAccount({ ...newAccount(), url: " https://git.example// ", hostId: "", caCertPath: " " })).toMatchObject({ url: "https://git.example", hostId: null, caCertPath: null });
  });
  it("tell a server that does not answer from a refused token", () => {
    expect(["network", "timeout", "authFailed", "notFound"].map((c) => healthOf(fail(c) as never))).toEqual(["offline", "offline", "refused", "failed"]);
    expect(healthOf(null)).toBe("ok");
  });
});

describe("lists of pulls", () => {
  it("join the accounts in the order of the groups, most recent first", () => {
    const groups = groupInboxes(new Map([["a", inbox(["ready", 1, 5], ["review", 2, 1])], ["b", inbox(["review", 3, 9])]]));
    expect(groups.map((g) => [g.group, g.items.map((i) => `${i.accountId}${i.pull.reference.number}`)])).toEqual([["review", ["b3", "a2"]], ["ready", ["a1"]]]);
  });
  it("name numbers and people as the services do", () => {
    expect([numberOf("gitlab", 3), numberOf("github", 3), initials("Ana Maria Lima"), initials("ana"), initials("")]).toEqual(["!3", "#3", "AL", "A", ""]);
  });
});

describe("changes", () => {
  const file = (patch: string | null): PullFile => ({ path: "b.ts", oldPath: "a.ts", change: "modified", additions: 0, deletions: 0, patch });
  const on = (path: string, oldLine: number | null, newLine: number | null) => ({ id: `${path}${oldLine}${newLine}`, resolvable: true, resolved: false, place: { path, oldLine, newLine } }) as PullThread;
  const PATCH = "@@ -3,3 +3,3 @@ class A {\n same\n-old\n+--now\n\\ No newline at end of file\n@@ -20 +20 @@\n-x\r\n+y\r\n";
  it("number the lines of each side", () => {
    expect(patchRows(PATCH).map((r) => (r.kind === "hunk" ? "@" : [r.old, r.now, r.text]))).toEqual(["@", [3, 3, "same"], [4, null, "old"], [null, 4, "--now"], "@", [20, null, "x"], [null, 20, "y"]]);
  });
  it("find the line of a conversation, also under the old name", () => {
    const { byLine, loose } = placeThreads(file(PATCH), patchRows(PATCH), [on("b.ts", null, 4), on("a.ts", 4, null), on("b.ts", 3, 3), on("b.ts", null, 99), on("other.ts", null, 4)]);
    expect([...byLine.keys()].sort()).toEqual(["+3", "+4", "-4"]);
    expect(loose).toHaveLength(1);
  });
  it("forget what was viewed when the file changes, without the name in the disk", () => {
    localStorage.clear();
    const key = viewKey("acme/secret", file("x"));
    expect(saveViewed(key, true)).toEqual([key]);
    expect(viewKey("acme/secret", file("y"))).not.toBe(key);
    expect(JSON.stringify(localStorage)).not.toContain("acme");
    expect(saveViewed(key, false)).toEqual([]);
  });
});

describe("merge", () => {
  const detail = (blockers: MergeBlocker[], canMerge = true) => ({ summary: { state: "open" }, canMerge, blockers }) as PullDetail;
  it("is for now, for later or not offered", () => {
    expect([mergeKind(detail([]), true), mergeKind(detail(["approvals", "pipelineRunning"]), true), mergeKind(detail(["approvals"]), false)]).toEqual(["now", "later", null]);
    expect([mergeKind(detail(["approvals", "conflicts"]), true), mergeKind(detail([], false), true)]).toEqual([null, null]);
  });
});

describe("loading", () => {
  beforeEach(() => mockIPC(() => undefined));
  afterEach(clearMocks);

  it("keeps the last answer when a refresh fails", async () => {
    const answers = [() => Promise.resolve(1), () => Promise.reject(fail("network"))];
    const one = effectScope().run(() => useLoad(() => answers.shift()!()))!;
    await one.load();
    await one.load(true);
    expect([one.data.value, one.error.value?.code]).toEqual([1, "network"]);
  });
  it("drops a late answer and never lets the automatic one interrupt", async () => {
    const ends: ((n: number) => void)[] = [];
    const ask = vi.fn(() => new Promise<number>((resolve) => ends.push(resolve)));
    const one = effectScope().run(() => useLoad(ask))!;
    const first = one.load();
    await one.load(true);
    expect(ask).toHaveBeenCalledTimes(1);
    const second = one.load();
    ends[1](2);
    ends[0](1);
    await Promise.all([first, second]);
    expect(one.data.value).toBe(2);
    expect(ask.mock.calls.map((c) => (c as unknown[])[0])).toEqual([true, true]);
  });
});

describe("inbox of every account", () => {
  const asked: [string, boolean][] = [];
  let answer: () => unknown;
  beforeEach(() => {
    vi.useFakeTimers();
    setActivePinia(createPinia());
    asked.length = 0;
    answer = () => inbox(["review", 1, 1]);
    mockIPC((cmd, args) => {
      if (cmd !== "forge_inbox") return;
      const { accountId, connect } = args as { accountId: string; connect: boolean };
      asked.push([accountId, connect]);
      return answer();
    });
  });
  afterEach(() => {
    clearMocks();
    vi.useRealTimers();
  });
  const setVault = (state: "locked" | "unlocked") => (useVault().status = { state, keychainAvailable: false, keychainEnabled: false });
  const settle = () => vi.advanceTimersByTimeAsync(0);

  it("starts by itself without opening a connection, and is forgotten when the vault locks", async () => {
    setVault("unlocked");
    useEntities().lists.forgeAccount = [{ ...newAccount(), id: "a" }];
    const forge = useForge();
    await settle();
    expect(asked).toEqual([["a", false]]);
    expect(forge.count).toBe(1);
    setVault("locked");
    await settle();
    expect(forge.count).toBe(0);
  });
  it("asks again for another address but not for another name", async () => {
    setVault("unlocked");
    const account = { ...newAccount(), id: "a" };
    useEntities().lists.forgeAccount = [account];
    useForge();
    await settle();
    useEntities().lists.forgeAccount = [{ ...account, name: "Other" }];
    await settle();
    expect(asked).toHaveLength(1);
    useEntities().lists.forgeAccount = [{ ...account, url: "https://other.example" }];
    await settle();
    expect(asked).toHaveLength(2);
  });
  it("leaves a silent server alone for longer, and asks at once when the window comes back", async () => {
    setVault("unlocked");
    useEntities().lists.forgeAccount = [{ ...newAccount(), id: "a" }];
    answer = () => { throw fail("network"); };
    const forge = useForge();
    await settle();
    await vi.advanceTimersByTimeAsync(180_000 * 3);
    expect(asked.length).toBeLessThan(4);
    answer = () => inbox();
    const before = asked.length;
    window.dispatchEvent(new Event("focus"));
    await settle();
    expect(asked).toHaveLength(before + 1);
    expect(forge.errorOf("a")).toBeNull();
  });
});

describe("projects", () => {
  it("reads a title from the name of the branch", () => {
    expect(["feature/88-gift-cards", "fix_slow_search", "2024-report", "main", ""].map(titleFrom)).toEqual(["Gift cards", "Fix slow search", "Report", "Main", ""]);
  });
  it("tells what was added and removed", () => {
    const items = (...ids: string[]) => ids.map((id) => ({ id, name: id }));
    expect(changeOf(items("a", "b"), items("b", "c"))).toEqual({ add: ["c"], remove: ["a"] });
  });
});

describe("news", () => {
  const every = { notifyReviews: true, notifyPipelines: true, notifyComments: true };
  const mine = (change: object) => ({ ...inbox(), mine: [{ ...pull(7, 100), headSha: "a", pipeline: "running", ...change }] }) as ForgeInbox;
  const said = (username: string, createdAt: number, system = false) => [{ comments: [{ author: { username }, createdAt, system }] }] as PullThread[];
  const kinds = async (before: ForgeInbox, after: ForgeInbox, threads: PullThread[] = [], wanted = every) => (await newsOf(before, after, wanted, () => Promise.resolve(threads))).map((n) => n.kind);

  it("tell of a review asked for, once", async () => {
    const asked = inbox(["review", 1, 1]);
    asked.items[0].pull.myReview = "pending";
    expect(await kinds(inbox(), asked)).toEqual(["review"]);
    expect(await kinds(asked, asked)).toEqual([]);
    expect(await kinds(inbox(), asked, [], { ...every, notifyReviews: false })).toEqual([]);
    // Only new commits: nobody asked again.
    const outdated = structuredClone(asked);
    outdated.items[0].pull.myReview = "approved";
    expect(await kinds(inbox(), outdated)).toEqual([]);
  });
  it("tell of a pipeline that ended, also one that was never seen running", async () => {
    expect(await kinds(mine({}), mine({ pipeline: "failed" }))).toEqual(["pipelineFailed"]);
    expect(await kinds(mine({ pipeline: "success" }), mine({ pipeline: "success", headSha: "b" }))).toEqual(["pipelinePassed"]);
    expect(await kinds(mine({ pipeline: "success" }), mine({ pipeline: "success" }))).toEqual([]);
    expect(await kinds(mine({ pipeline: "failed" }), mine({ pipeline: "running" }))).toEqual([]);
  });
  it("tell of the comments of other people, not of mine nor of the service", async () => {
    const after = mine({ updatedAt: 200 });
    expect(await kinds(mine({}), after, said("bia", 150))).toEqual(["comment"]);
    expect(await kinds(mine({}), after, said("ana", 150))).toEqual([]);
    expect(await kinds(mine({}), after, said("bia", 150, true))).toEqual([]);
    expect(await kinds(mine({}), after, said("bia", 90))).toEqual([]);
  });
  it("say only once that a comment mentions me", async () => {
    const after = mine({ updatedAt: 200 });
    const { project, number } = after.mine[0].reference;
    after.mentions = [{ id: "m", target: "pull", project, number, title: "", url: "", author: { username: "bia", name: "", avatarUrl: null }, createdAt: 150 }];
    expect(await kinds(mine({}), after, said("bia", 150))).toEqual(["mention"]);
    // The mentions had failed before: all of them would look new.
    expect(await kinds({ ...mine({}), mentionsError: fail("denied") as never }, { ...after, mine: [] })).toEqual([]);
  });
});
