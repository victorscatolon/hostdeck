/* eslint-disable @typescript-eslint/only-throw-error -- the format of the errors of the core */
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { nextTick, type Component } from "vue";
import { forgeAccounts, forgeMock } from "../../dev/mock/forge";
import AccountDialog from "@/dialogs/forge/AccountDialog.vue";
import MergeDialog from "@/dialogs/forge/MergeDialog.vue";
import NewIssueDialog from "@/dialogs/forge/NewIssueDialog.vue";
import NewPullDialog from "@/dialogs/forge/NewPullDialog.vue";
import RenewDialog from "@/dialogs/forge/RenewDialog.vue";
import { dayFromNow } from "@/lib/accounts/expiry";
import { i18n } from "@/i18n";
import type { PullDiff } from "@/ipc/bindings/PullDiff";
import type { PullDetail } from "@/ipc/bindings/PullDetail";
import { useEntities } from "@/stores/entities";
import { useForge } from "@/stores/forge";
import { useSync } from "@/stores/sync";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";
import GitView from "@/views/forge/GitView.vue";
import IssuePane from "@/views/forge/IssuePane.vue";
import PullPane from "@/views/forge/PullPane.vue";

/** The screens against the core of the simulator. */
type Args = Record<string, unknown>;
let calls: [string, Args][];
let handlers: Record<string, (a: Args) => unknown>;
const open: (() => void)[] = [];
const sent = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);
const until = <T>(check: () => T) => vi.waitFor(check, { timeout: 1500, interval: 20 });
const text = () => document.body.textContent;
const button = (name: string) => {
  const all = [...document.querySelectorAll<HTMLElement>("button, [role=tab], [role=radio]")];
  const found = all.find((b) => b.textContent.trim() === name || b.getAttribute("aria-label") === name) ?? all.find((b) => b.textContent.includes(name));
  if (!found) throw new Error(`no button ${name}`);
  return found;
};
function show(view: unknown, props: Record<string, unknown>) {
  const one = mount(view as Component, { props, attachTo: document.body, global: { plugins: [i18n] } });
  open.push(() => one.unmount());
  return one;
}

beforeEach(() => {
  setActivePinia(createPinia());
  i18n.global.locale.value = "en";
  calls = [];
  handlers = {};
  const fail = (code: string, message = "") => {
    throw { code, message, detail: null };
  };
  const core = forgeMock(fail);
  mockIPC(async (cmd, args) => {
    const a = JSON.parse(JSON.stringify(args ?? {})) as Args;
    calls.push([cmd, a]);
    if (cmd === "secret_save") return "new-secret";
    if (cmd === "entity_save") return a.value;
    const run = handlers[cmd] ?? core[cmd];
    return run ? structuredClone(await run(a)) : null;
  });
  const entities = useEntities();
  entities.lists.forgeAccount = forgeAccounts();
  entities.loaded = true;
  useVault().status = { state: "unlocked", keychainAvailable: false, keychainEnabled: false };
});
afterEach(() => {
  open.splice(0).forEach((close) => close());
  document.body.innerHTML = "";
  clearMocks();
});

const leaf = { leafId: "leaf", visible: true, active: true };
const pane = { kind: "pull", accountId: "forge-1", project: "platform/storefront", number: 412, title: "" };

describe("git page", () => {
  it("shows the inbox by group and opens a pull", async () => {
    show(GitView, { ...leaf, pane: { kind: "git" } });
    await until(() => expect(text()).toContain("Waiting for your review"));
    expect(text()).toContain("Search is slow on mobile");
    const opened = vi.spyOn(useTabs(), "open");
    button("Cache the product search").click();
    expect(opened.mock.calls[0][0]).toMatchObject({ kind: "pull", project: "platform/storefront", number: 418 });
  });
  it("keeps the other groups when only the mentions fail", async () => {
    const whole = forgeMock((() => undefined) as never).forge_inbox({}) as object;
    handlers.forge_inbox = () => ({ ...whole, mentions: [], mentionsError: { code: "permissionDenied", message: "", detail: null } });
    show(GitView, { ...leaf, pane: { kind: "git" } });
    await until(() => expect(text()).toContain("The mentions of Larkspur could not be read"));
    expect(text()).toContain("Retry failed webhooks");
  });
  it("says what to do when the server does not answer", async () => {
    handlers.forge_inbox = () => {
      throw { code: "network", message: "", detail: null };
    };
    show(GitView, { ...leaf, pane: { kind: "git" } });
    await until(() => expect(text()).toContain("If it needs a VPN"));
    expect(text()).not.toContain("Nothing needs you now");
  });
  it("lists pulls and accounts", async () => {
    show(GitView, { ...leaf, pane: { kind: "git" } });
    button("Pull requests").click();
    await until(() => expect(text()).toContain("Try a new image format"));
    button("Accounts").click();
    await until(() => expect(text()).toContain("git.larkspur.example"));
  });
});

describe("a pull", () => {
  it("shows the conversation, hiding what the service wrote until asked", async () => {
    show(PullPane, { ...leaf, pane: { ...pane, number: 409 } });
    await until(() => expect(text()).toContain("Should this expire with the price list?"));
    expect(text()).toContain("Cannot be merged yet: approvals are missing");
    expect(text()).not.toContain("added 2 commits");
    document.querySelector<HTMLElement>("button[role=checkbox]")!.click();
    await until(() => expect(text()).toContain("added 2 commits"));
  });
  it("shows the log of a job", async () => {
    show(PullPane, { ...leaf, pane });
    await until(() => button("Pipeline"));
    button("Pipeline").click();
    await until(() => button("integration"));
    // The one that failed is already open.
    await until(() => expect(text()).toContain("Expected 200, received 504"));
    expect(button("integration").getAttribute("aria-pressed")).toBe("true");
  });
  it("cancels both requests when closed", async () => {
    handlers.forge_pull = handlers.forge_threads = () => new Promise(() => undefined);
    show(PullPane, { ...leaf, pane });
    await until(() => expect(sent("forge_threads")).toHaveLength(1));
    open.pop()!();
    await until(() => expect(sent("op_cancel").map((a) => a.opId).sort()).toEqual([sent("forge_pull")[0].opId, sent("forge_threads")[0].opId].sort()));
  });
});

const type = (at: HTMLInputElement | HTMLTextAreaElement, value: string) => {
  at.value = value;
  at.dispatchEvent(new Event("input"));
};
const box = (label: string) => document.querySelector<HTMLTextAreaElement>(`textarea[aria-label="${label}"]`)!;
const actions = () => sent("forge_act").map((a) => a.action);

describe("acting on a pull", () => {
  const start = async (number: number) => {
    const one = show(PullPane, { ...leaf, pane: { ...pane, number } });
    await until(() => expect(box("Write a comment")).toBeTruthy());
    return one;
  };
  it("replies and resolves, and shows what the service has afterwards", async () => {
    await start(409);
    type(box("Write a reply"), "It does now");
    await nextTick();
    button("Reply").click();
    await until(() => expect(text()).toContain("It does now"));
    expect(actions()).toEqual([{ type: "reply", thread: "t1", body: "It does now" }]);
    expect(box("Write a reply").value).toBe("");
    button("Resolve").click();
    await until(() => expect(text()).toContain("Resolved"));
    expect(actions()[1]).toEqual({ type: "resolve", thread: "t1", resolved: true });
  });
  it("keeps the text and reads everything again when nobody confirms the comment", async () => {
    await start(412);
    handlers.forge_act = () => {
      throw { code: "timeout", message: "", detail: null };
    };
    type(box("Write a comment"), "Hello");
    await nextTick();
    const before = sent("forge_threads").length;
    button("Comment").click();
    await until(() => expect(text()).toContain("It may have been done"));
    expect(box("Write a comment").value).toBe("Hello");
    expect(sent("forge_threads").length).toBe(before + 1);
    expect(actions()).toHaveLength(1);
  });
  it("asks before closing the tab with a text that was not sent", async () => {
    const register = vi.spyOn(useTabs(), "register");
    await start(412);
    const { canClose } = register.mock.calls[0][1];
    const confirm = vi.spyOn(useUi(), "confirm").mockResolvedValue(false);
    expect(await canClose!([])).toBe(true);
    type(box("Write a comment"), "Hello");
    expect(await canClose!([])).toBe(false);
    expect(confirm).toHaveBeenCalledTimes(1);
  });
  it("approves the commit on the screen, with the password when the project asks", async () => {
    await start(418);
    button("Approve").click();
    await until(() => expect(text()).not.toContain("1 approval missing"));
    expect(sent("forge_act")[0]).toMatchObject({ action: { type: "approve", headSha: expect.stringMatching(/^418/) as string }, password: null });
  });
  it("does not send an approval when the password is not given", async () => {
    const detail = forgeMock((() => undefined) as never).forge_pull({ pull: { project: "platform/storefront", number: 415 } }) as object;
    handlers.forge_pull = () => ({ ...detail, passwordToApprove: true });
    const prompt = vi.spyOn(useUi(), "prompt").mockResolvedValueOnce(null).mockResolvedValueOnce("secret");
    await start(415);
    button("Approve").click();
    await until(() => expect(prompt).toHaveBeenCalledTimes(1));
    await nextTick();
    expect(actions()).toHaveLength(0);
    await until(() => expect(button("Approve").hasAttribute("disabled")).toBe(false));
    button("Approve").click();
    await until(() => expect(sent("forge_act")[0].password).toBe("secret"));
  });
  it("comments on a line of the changes and shows it there", async () => {
    localStorage.clear();
    await start(409);
    button("Changes").click();
    await until(() => button("Comment on line 41"));
    // The conversation that was already there, under its line.
    expect(document.querySelector('[data-line="+42"]')?.textContent).toContain("Should this expire");
    button("Comment on removed line 40").click();
    await until(() => expect(box("Comment on removed line 40")).toBeTruthy());
    type(box("Comment on removed line 40"), "Keep it");
    await nextTick();
    document.querySelector<HTMLElement>('[data-line="-40"] button[type=submit]')!.click();
    await until(() => expect(document.querySelector('[data-line="-40"]')?.textContent).toContain("Keep it"));
    expect(actions()).toEqual([{ type: "commentLine", body: "Keep it", path: "src/search/cache.ts", oldPath: "src/search/cache.ts", oldLine: 40, newLine: null, baseSha: "base", startSha: "base", headSha: expect.stringMatching(/^409/) as string }]);
    expect(document.querySelector('textarea[aria-label="Comment on removed line 40"]')).toBeNull();
  });
  it("shows a draft apart when its line changes, instead of moving it to other code", async () => {
    localStorage.clear();
    const make = forgeMock((() => undefined) as never).forge_diff;
    const diff = make({ pull: { project: "platform/storefront", number: 409 } }) as PullDiff;
    let now = { ...diff, headSha: "old" };
    handlers.forge_diff = () => now;
    await start(409);
    button("Changes").click();
    await until(() => button("Comment on line 41"));
    button("Comment on line 41").click();
    await until(() => expect(box("Comment on line 41")).toBeTruthy());
    type(box("Comment on line 41"), "Why now?");
    now = { ...diff, files: diff.files.map((f) => ({ ...f, patch: f.patch?.replace("found.until < Date.now()", "found.stale") ?? null })) };
    [...document.querySelectorAll<HTMLElement>("[role=status] button")].find((b) => b.textContent === "Refresh")!.click();
    await until(() => expect(text()).toContain("These comments were not sent"));
    expect(text()).toContain("Why now?");
    expect(box("Comment on line 41")).toBeNull();
    button("Discard").click();
    await until(() => expect(text()).not.toContain("Why now?"));
    expect(actions()).toHaveLength(0);
  });
  it("is one stop of Tab in the lines, and the arrows walk", async () => {
    localStorage.clear();
    await start(409);
    button("Changes").click();
    await until(() => button("Comment on line 41"));
    const stops = () => [...document.querySelectorAll<HTMLElement>("[data-row]")].filter((b) => b.tabIndex === 0);
    expect(stops()).toHaveLength(1);
    stops()[0].focus();
    document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    await nextTick();
    expect(document.activeElement?.getAttribute("aria-label")).toBe("Comment on removed line 40");
    expect(stops()).toEqual([document.activeElement]);
  });
  it("goes to the next file once one was viewed", async () => {
    localStorage.clear();
    await start(409);
    button("Changes").click();
    await until(() => expect(text()).toContain("0 of 3 viewed"));
    document.querySelector<HTMLElement>("header button[role=checkbox]")!.click();
    await until(() => expect(text()).toContain("1 of 3 viewed"));
    expect(text()).toContain("Only the name changed.");
  });
  it("offers only what the service can do", async () => {
    handlers.forge_capabilities = () => ({ requestChanges: true, autoMerge: false, resolveThreads: false, manualJobs: false, cancelJobs: false, rotateToken: false });
    await start(409);
    expect(() => button("Resolve")).toThrow();
    expect(() => button("Merge when ready")).toThrow();
    button("Pipeline").click();
    await until(() => button("staging"));
    button("staging").click();
    await until(() => expect(text()).toContain("Manual"));
    expect(() => button("Start")).toThrow();
  });
  it("merges only after the confirmation", async () => {
    await start(401);
    const opened = vi.spyOn(useUi(), "open");
    button("Merge").click();
    await until(() => expect(opened).toHaveBeenCalled());
    expect(actions()).toHaveLength(0);
    show(MergeDialog, opened.mock.calls[0][1] as Record<string, unknown>);
    await until(() => button("Merge now"));
    button("Merge now").click();
    await until(() => expect(text()).toContain("Merged"));
    expect(actions()).toEqual([{ type: "merge", headSha: expect.stringMatching(/^401/) as string, squash: false, removeBranch: true, whenReady: false }]);
  });
  it("asks before running again what had passed, but not what failed", async () => {
    const confirm = vi.spyOn(useUi(), "confirm").mockResolvedValue(false);
    await start(412);
    button("Pipeline").click();
    await until(() => button("compile"));
    button("compile").click();
    await until(() => button("Run again"));
    button("Run again").click();
    await until(() => expect(confirm).toHaveBeenCalledTimes(1));
    expect(sent("forge_run_job")).toHaveLength(0);
    button("integration").click();
    await until(() => expect(button("Run again").hasAttribute("disabled")).toBe(false));
    button("Run again").click();
    await until(() => expect(sent("forge_run_job")).toHaveLength(1));
    expect(confirm).toHaveBeenCalledTimes(1);
  });
  it("does not offer a squash that the project decides", async () => {
    const detail = forgeMock((() => undefined) as never).forge_pull({ pull: { project: "platform/storefront", number: 412 } }) as PullDetail;
    const resolve = vi.fn();
    const one = show(MergeDialog, { kind: "github", autoMerge: true, resolve, detail: { ...detail, blockers: [], squashRule: "always" } });
    await until(() => expect(text()).toContain("as the project requires"));
    button("Merge now").click();
    expect(resolve.mock.calls[0][0]).toMatchObject({ squash: true });
    one.unmount();
    show(MergeDialog, { kind: "github", autoMerge: true, resolve, detail: { ...detail, blockers: [], squash: true, squashRule: "never" } });
    await until(() => expect(text()).toContain("Merge now"));
    expect(text()).not.toContain("squash");
    button("Merge now").click();
    expect(resolve.mock.calls[1][0]).toMatchObject({ squash: false });
  });
  it("starts a manual job only after the confirmation", async () => {
    const confirm = vi.spyOn(useUi(), "confirm").mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    await start(412);
    button("Pipeline").click();
    await until(() => button("staging"));
    button("staging").click();
    await until(() => button("Start"));
    button("Start").click();
    await until(() => expect(confirm).toHaveBeenCalledTimes(1));
    expect(sent("forge_run_job")).toHaveLength(0);
    await until(() => expect(button("Start").hasAttribute("disabled")).toBe(false));
    button("Start").click();
    await until(() => button("Cancel job"));
    expect(sent("forge_run_job")[0]).toMatchObject({ job: "20", action: "start" });
  });
});

describe("account form", () => {
  it("needs a token", async () => {
    show(AccountDialog, {});
    await until(() => button("Save"));
    button("Save").click();
    await until(() => expect(text()).toContain("Fill in this field"));
    expect(sent("entity_save")).toHaveLength(0);
  });
  it("tests the account, keeps the date of the token and saves", async () => {
    handlers.forge_test = () => ({ user: { username: "ana", name: "Ana Lima", avatarUrl: null }, version: "18", tokenExpiresOn: "2027-06-01", scopes: ["read_api"], missingScopes: ["api", "read:notification"] });
    show(AccountDialog, { value: forgeAccounts()[0] });
    await until(() => button("Test"));
    button("Test").click();
    await until(() => expect(text()).toContain("Ana Lima"));
    expect(text()).toContain("merging: the token needs the api scope");
    expect(text()).toContain("mentions: the token needs the read:notification scope");
    button("Save").click();
    await until(() => expect(sent("entity_save")).toHaveLength(1));
    expect(sent("entity_save")[0].value).toMatchObject({ id: "forge-1", tokenExpiresOn: "2027-06-01", secretId: "forge-token" });
  });
  it("asks before sending the token in the open, again for another address", async () => {
    const confirm = vi.spyOn(useUi(), "confirm").mockResolvedValue(false);
    show(AccountDialog, { value: { ...forgeAccounts()[0], url: "http://git.larkspur.example", allowPlainHttp: true } });
    await until(() => button("Test"));
    type(document.querySelector<HTMLInputElement>("input[type=url]")!, "http://other.example");
    await nextTick();
    button("Test").click();
    await until(() => expect(confirm).toHaveBeenCalledTimes(1));
    expect(sent("forge_test")).toHaveLength(0);
  });
});

const picker = (label: string) => document.querySelector<HTMLElement>(`button[aria-label^="${label}:"]`)!;
/** Opens a list of choices and takes one. */
async function choose(label: string, option: string) {
  picker(label).click();
  const found = () => [...document.querySelectorAll<HTMLElement>("[role=option]")].find((o) => o.textContent.trim() === option);
  await until(() => expect(found()).toBeTruthy());
  found()!.click();
}
const alsoChoose = async (option: string) => {
  await nextTick();
  [...document.querySelectorAll<HTMLElement>("[role=option]")].find((o) => o.textContent.trim() === option)!.click();
};
/** A list with several choices answers when it closes. */
const closeList = async () => {
  document.querySelector("[role=listbox]")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  await until(() => expect(document.querySelector("[role=listbox]")).toBeNull());
};
const submit = () => document.querySelector("form")!.dispatchEvent(new Event("submit", { cancelable: true }));
const field = (label: string) => {
  const at = [...document.querySelectorAll("label")].find((l) => l.textContent.trim().startsWith(label))!;
  return document.getElementById(at.htmlFor) as HTMLInputElement | HTMLTextAreaElement;
};

describe("a token about to end", () => {
  const near = { ...forgeAccounts()[0], tokenExpiresOn: dayFromNow(5) };
  it("is renewed from the first page, saying when the other computers will not get it", async () => {
    useEntities().lists.forgeAccount = [near];
    show(GitView, { ...leaf, pane: { kind: "git" } });
    await until(() => expect(text()).toContain("Expires in 5 days."));
    const opened = vi.spyOn(useUi(), "open");
    await until(() => button("Renew"));
    button("Renew").click();
    expect(opened.mock.calls[0][0]).toBe("forgeRenew");
    const dialog = show(RenewDialog, { account: near });
    await until(() => expect(text()).toContain("The other computers will need the new token"));
    submit();
    await until(() => expect(dialog.emitted("close")).toBeTruthy());
    expect(sent("forge_renew_token")).toEqual([{ accountId: "forge-1", expiresOn: dayFromNow(364) }]);
  });
  it("says that the token was replaced and lost", async () => {
    handlers.forge_renew_token = () => {
      throw { code: "internal", message: "", detail: "tokenNotSaved" };
    };
    show(RenewDialog, { account: near });
    await until(() => expect(document.querySelector("form")).not.toBeNull());
    submit();
    await until(() => expect(text()).toContain("Create another one on the site"));
  });
  it("asks the sync only once for a newer one when refused", async () => {
    handlers.forge_inbox = () => {
      throw { code: "authFailed", message: "", detail: null };
    };
    useSync().status = { phase: { state: "idle" }, provider: "x", lastSync: null, pendingOps: 0, includeSecrets: true };
    show(GitView, { ...leaf, pane: { kind: "git" } });
    await until(() => expect(sent("forge_inbox")).toHaveLength(2));
    await until(() => expect(text()).toContain("Token refused"));
    await useForge().ask("forge-1", false);
    expect(sent("sync_now")).toHaveLength(1);
  });
});

describe("projects", () => {
  it("opens one, with its parts, and goes back", async () => {
    show(GitView, { ...leaf, pane: { kind: "git" } });
    button("Projects").click();
    await until(() => expect(text()).toContain("platform/payments"));
    // The starred ones come first.
    expect(text().indexOf("design/tokens")).toBeLessThan(text().indexOf("platform/payments"));
    button("storefront").click();
    await until(() => expect(sent("forge_pulls").at(-1)!.filter).toMatchObject({ project: "platform/storefront", role: "any" }));
    button("Branches").click();
    await until(() => expect(text()).toContain("Has a pull request"));
    const dialog = vi.spyOn(useUi(), "open");
    button("New pull request from fix/slow-search").click();
    expect(dialog.mock.calls[0]).toMatchObject(["forgePullNew", { project: "platform/storefront", branch: "fix/slow-search" }]);
    button("Pipelines").click();
    await until(() => expect(text()).toContain("Upgrade the payment client"));
    button("Retry failed webhooks").click();
    await until(() => button("All pipelines"));
    button("Back to the projects").click();
    await until(() => expect(text()).toContain("design/tokens"));
  });
});

describe("a new pull", () => {
  const props = () => ({ account: forgeAccounts()[0], project: "platform/storefront", branch: "feature/88-gift-cards" });
  it("starts from the branch and the template, and opens what was created", async () => {
    const dialog = show(NewPullDialog, props());
    await until(() => expect(field("Description").value).toContain("## How to test"));
    expect(field("Title").value).toBe("Gift cards");
    expect(picker("Into the branch").textContent).toContain("main");
    const opened = vi.spyOn(useTabs(), "open");
    submit();
    await until(() => expect(dialog.emitted("close")).toBeTruthy());
    expect(sent("forge_create_pull")[0].pull).toEqual({
      project: "platform/storefront", sourceBranch: "feature/88-gift-cards", targetBranch: "main", title: "Gift cards", body: "## What changes\n\n## How to test\n", reviewers: [], draft: false, removeBranch: true,
    });
    expect(opened.mock.calls[0][0]).toMatchObject({ kind: "pull", title: "Gift cards" });
  });
  it("keeps the description already written", async () => {
    let answer = (): void => undefined;
    const whole = forgeMock((() => undefined) as never).forge_project({ project: "platform/storefront" });
    handlers.forge_project = () => new Promise((resolve) => (answer = () => resolve(whole)));
    show(NewPullDialog, props());
    await until(() => expect(sent("forge_project")).toHaveLength(1));
    type(field("Description"), "Mine");
    answer();
    await until(() => expect(picker("Into the branch").textContent).toContain("main"));
    expect(field("Description").value).toBe("Mine");
  });
  it("does not go from a branch to itself", async () => {
    show(NewPullDialog, { ...props(), branch: "main" });
    await until(() => expect(text()).toContain("Choose another branch."));
    submit();
    await nextTick();
    expect(sent("forge_create_pull")).toHaveLength(0);
  });
  it("says that it may exist when the answer is lost", async () => {
    handlers.forge_create_pull = () => {
      throw { code: "timeout", message: "", detail: null };
    };
    const dialog = show(NewPullDialog, props());
    await until(() => expect(picker("Into the branch").textContent).toContain("main"));
    submit();
    await until(() => expect(text()).toContain("It may have been created"));
    expect(dialog.emitted("close")).toBeFalsy();
  });
});

describe("issues", () => {
  const issue = { ...pane, kind: "issue", number: 77 };
  it("lists mine, and all only inside a project", async () => {
    show(GitView, { ...leaf, pane: { kind: "git" } });
    button("Issues").click();
    await until(() => expect(text()).toContain("Gift cards at the checkout"));
    expect(text()).not.toContain("Wrong currency in the receipt");
    expect(sent("forge_issues")[0].filter).toMatchObject({ role: "assignee", project: null, closed: false });
  });
  it("sends only what changed in the labels", async () => {
    show(IssuePane, { ...leaf, pane: issue });
    await until(() => expect(text()).toContain("four seconds"));
    await choose("Labels", "mobile");
    await alsoChoose("bug");
    await closeList();
    await until(() => expect(sent("forge_act_on_issue")).toHaveLength(1));
    expect(sent("forge_act_on_issue")[0].action).toEqual({ type: "labels", add: ["mobile"], remove: ["bug"] });
  });
  it("answers, comments and closes", async () => {
    show(IssuePane, { ...leaf, pane: issue });
    await until(() => expect(text()).toContain("four seconds"));
    type(box("Write a comment"), "On it");
    await nextTick();
    button("Comment").click();
    await until(() => expect(text()).toContain("On it"));
    button("Close issue").click();
    await until(() => button("Reopen issue"));
    expect(sent("forge_act_on_issue").map((a) => a.action)).toEqual([{ type: "comment", body: "On it" }, { type: "setOpen", open: false }]);
  });
  it("creates one in the chosen project", async () => {
    show(NewIssueDialog, { account: forgeAccounts()[0] });
    await until(() => field("Title"));
    submit();
    await until(() => expect(text()).toContain("Fill in this field."));
    await choose("Project", "platform/payments");
    type(field("Title"), "Refund twice");
    submit();
    await until(() => expect(sent("forge_create_issue")).toHaveLength(1));
    expect(sent("forge_create_issue")[0].issue).toEqual({ project: "platform/payments", title: "Refund twice", body: "", labels: [], assignees: [] });
  });
});
