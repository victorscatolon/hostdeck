/* eslint-disable @typescript-eslint/only-throw-error -- the format of the errors of the core */
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { nextTick, type Component } from "vue";
import { forgeAccounts, forgeMock } from "../../dev/mock/forge";
import AccountDialog from "@/dialogs/forge/AccountDialog.vue";
import { i18n } from "@/i18n";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";
import GitView from "@/views/forge/GitView.vue";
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
    button("integration").click();
    await until(() => expect(text()).toContain("Expected 200, received 504"));
  });
  it("cancels both requests when closed", async () => {
    handlers.forge_pull = handlers.forge_threads = () => new Promise(() => undefined);
    show(PullPane, { ...leaf, pane });
    await until(() => expect(sent("forge_threads")).toHaveLength(1));
    open.pop()!();
    await until(() => expect(sent("op_cancel").map((a) => a.opId).sort()).toEqual([sent("forge_pull")[0].opId, sent("forge_threads")[0].opId].sort()));
  });
});

describe("account form", () => {
  const type = (at: HTMLInputElement, value: string) => {
    at.value = value;
    at.dispatchEvent(new Event("input"));
  };
  it("needs a token", async () => {
    show(AccountDialog, {});
    await until(() => button("Save"));
    button("Save").click();
    await until(() => expect(text()).toContain("Fill in this field"));
    expect(sent("entity_save")).toHaveLength(0);
  });
  it("tests the account, keeps the date of the token and saves", async () => {
    handlers.forge_test = () => ({ user: { username: "ana", name: "Ana Lima", avatarUrl: null }, version: "18", tokenExpiresOn: "2027-06-01", scopes: ["read_api"], missingScopes: ["api"] });
    show(AccountDialog, { value: forgeAccounts()[0] });
    await until(() => button("Test"));
    button("Test").click();
    await until(() => expect(text()).toContain("Ana Lima"));
    expect(text()).toContain("the token needs the api scope");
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
