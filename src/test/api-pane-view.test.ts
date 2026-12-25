/* eslint-disable @typescript-eslint/only-throw-error -- the format of the errors of the core */
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { mount, type VueWrapper } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { apiMock } from "../../dev/mock/api";
import { i18n } from "@/i18n";
import type { ApiChanged } from "@/ipc/bindings/ApiChanged";
import type { PaneSpec } from "@/lib/layout";
import { useApi } from "@/stores/api";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";
import ApiPane from "@/views/ApiPane.vue";

/** The pane against the core of the simulator, which keeps requests, revisions and drafts in memory. */
type Args = Record<string, unknown>;
let calls: [string, Args][];
/** Instead of the simulator. */
let handlers: Record<string, (a: Args) => unknown>;
let core: ReturnType<typeof apiMock>;
let pane: VueWrapper<InstanceType<typeof ApiPane>>;
const cancelled = new Set<string>();
const sent = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);
const until = <T>(check: () => T) => vi.waitFor(check, { timeout: 5000, interval: 20 });

beforeEach(async () => {
  setActivePinia(createPinia());
  i18n.global.locale.value = "en";
  localStorage.clear();
  calls = [];
  cancelled.clear();
  handlers = {};
  const internals = () => (window as unknown as { __TAURI_INTERNALS__: { runCallback: (id: number, data: unknown) => void } }).__TAURI_INTERNALS__;
  core = apiMock({
    emit: (event, payload) => event === "api:changed" && void useApi().changed(payload as ApiChanged).catch(() => undefined),
    fail: (code, message = "", detail = null) => {
      throw { code, message, detail };
    },
    sender: ({ id }) => {
      let index = 0;
      return (message) => internals().runCallback(id, { index: index++, message });
    },
    cancelled: (opId) => cancelled.has(opId),
    locked: () => false,
    history: () => true,
    connect: () => Promise.resolve(),
  });
  mockIPC((cmd, args) => {
    calls.push([cmd, args as Args]);
    if (cmd === "op_cancel") cancelled.add((args as Args).opId as string);
    if (handlers[cmd]) return handlers[cmd](args as Args);
    return core.run(cmd, args as Args)?.then((x) => x.value);
  });
  await useApi().load();
});
afterEach(() => {
  pane.unmount();
  document.body.innerHTML = "";
  clearMocks();
});

async function open(requestId: string | null, collectionId = "a-shop", more: Partial<Extract<PaneSpec, { kind: "api" }>> = {}) {
  const tools = document.createElement("div");
  tools.id = "pane-tools-leaf";
  document.body.append(tools);
  useVault().status = { state: "unlocked", keychainAvailable: true, keychainEnabled: true };
  pane = mount(ApiPane, {
    props: { leafId: "leaf", pane: { kind: "api", collectionId, open: requestId ? [{ requestId }] : [], active: 0, ...more }, visible: true, active: true },
    global: { plugins: [i18n] },
    attachTo: document.body,
  });
  await until(() => expect(pane.find('[role="treeitem"]').exists()).toBe(true));
  if (requestId) await until(() => expect(address().value).not.toBe(""));
}
const address = () => pane.get('input[aria-label="Address"]').element as HTMLInputElement;
const tabs = () => pane.findAll('[aria-label="Open requests"] [role="tab"]').map((x) => x.text());
const active = () => pane.get('[aria-label="Open requests"] [aria-selected="true"]');
const key = (k: string, more: KeyboardEventInit = {}) => address().dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...more }));
const type = (text: string) => pane.get('input[aria-label="Address"]').setValue(text);
const button = (name: string) => [...document.querySelectorAll<HTMLButtonElement>("button")].find((b) => (b.textContent.trim() || b.ariaLabel) === name)!;
const response = () => pane.get('[aria-label="Response"]');
const row = (name: string) => pane.findAll('[role="treeitem"]').find((r) => r.text().includes(name))!;

describe("the request on the screen", () => {
  it("shows the query of the address in the table, and what is written in the table in the address", async () => {
    await open("ar-orders");
    expect(address().value).toBe("{{base}}/{{apiVersion}}/orders?status={{status}}&limit={{pageSize}}");
    await type("{{base}}/orders?status=paid&page=2");
    const value = (name: string) => pane.find<HTMLInputElement>(`input[aria-label="Value of ${name}"]`);
    expect([value("status").element.value, value("page").element.value, value("customer").exists()]).toEqual(["paid", "2", true]);
    await value("page").setValue("3&4");
    expect(address().value).toBe("{{base}}/orders?status=paid&page=3%264");
  });
  it("writing an address ending in a mark does not lose what was typed", async () => {
    await open("ar-health");
    for (const text of ["{{base}}/x?", "{{base}}/x?a", "{{base}}/x?a=", "{{base}}/x?a=1&"]) {
      await type(text);
      expect(address().value).toBe(text);
    }
  });
  it("a pasted cURL command fills everything in", async () => {
    await open("ar-health");
    const paste = new Event("paste", { bubbles: true, cancelable: true });
    Object.assign(paste, { clipboardData: { getData: () => "curl -X PUT https://api.example.com/v1/things?a=1 -H 'X-Trace: 1' -d '{}'" } });
    address().dispatchEvent(paste);
    expect(paste.defaultPrevented).toBe(true);
    await until(() => expect(address().value).toBe("https://api.example.com/v1/things?a=1"));
    expect(active().text()).toContain("PUT");
    expect(active().text()).toContain("Health");
  });
  it("Mod+S saves; the mark of unsaved goes away and the core has it", async () => {
    await open("ar-orders");
    expect(active().find('[aria-label="Unsaved changes"]').exists()).toBe(false);
    await type("{{base}}/saved");
    expect(active().find('[aria-label="Unsaved changes"]').exists()).toBe(true);
    key("s", { ctrlKey: true });
    await until(() => expect(core.control.request("ar-orders").url).toBe("{{base}}/saved"));
    await until(() => expect(active().find('[aria-label="Unsaved changes"]').exists()).toBe(false));
  });
  it("two versions of the address: shows both and keeps the one chosen", async () => {
    await open("ar-order");
    await type("mine");
    core.control.remoteEdit("ar-order", { url: "theirs" });
    await until(() => expect(button("Compare")).toBeTruthy());
    button("Compare").click();
    await until(() => expect(document.querySelector('[role="dialog"]')?.textContent).toMatch(/theirs[\s\S]*mine/));
    button("Use the saved version").click();
    await until(() => expect(address().value).toBe("theirs"));
    expect(core.control.request("ar-order").url).toBe("theirs");
  });
});

describe("sending", () => {
  it("Mod+Enter sends what is on the screen, not what is saved", async () => {
    await open("ar-orders");
    await type("{{base}}/missing");
    key("Enter", { ctrlKey: true });
    await until(() => expect(response().text()).toContain("404 Not Found"));
    expect(sent("api_send")).toHaveLength(1);
    expect(sent("api_send")[0].call).toMatchObject({ request: { url: "{{base}}/missing" }, environmentId: "e-staging" });
  });
  it("Send becomes Cancel, keeps the focus, and cancelling says so", async () => {
    await open("ar-timeout", "a-int");
    const send = button("Send");
    send.focus();
    send.click();
    await until(() => expect(send.textContent.trim()).toBe("Cancel"));
    expect(document.activeElement).toBe(send);
    // The second half of a double click.
    send.click();
    expect(sent("op_cancel")).toHaveLength(0);
    await new Promise((r) => setTimeout(r, 420));
    send.click();
    await until(() => expect(response().text()).toContain("The request was cancelled"));
    expect(send.textContent.trim()).toBe("Send");
  });
  it("a refused certificate shows its fingerprint, and trusting it sends again", async () => {
    await open("ar-cert", "a-int");
    button("Send").click();
    await until(() => expect(response().text()).toContain("SHA256:4f9b"));
    button("Trust this certificate").click();
    await until(() => expect(response().text()).toContain("200 OK"));
    expect(sent("api_certificate_trust")[0]).toMatchObject({ collectionId: "a-int", address: "self-signed.internal.example.com:443" });
  });
  it("scripts from outside: asks before sending, and nothing goes out until there is an answer", async () => {
    await open("ar-refund", "a-pay");
    button("Send").click();
    await until(() => expect(document.querySelector('[role="dialog"]')?.textContent).toContain("pm.variables.set"));
    expect(sent("api_send")).toHaveLength(0);
    button("Send without scripts").click();
    await until(() => expect(response().text()).toContain("200 OK"));
    expect(sent("api_send")).toHaveLength(1);
    expect(response().text()).toContain("did not run");
  });
  it("scripts from outside: also asks when the list of requests is still on its way", async () => {
    let arrive!: () => void;
    const gate = new Promise<void>((done) => (arrive = done));
    handlers.api_tree = async (a) => (await gate, (await core.run("api_tree", a))!.value);
    const opening = open("ar-refund", "a-pay");
    await until(() => expect(button("Send")).toBeTruthy());
    button("Send").click();
    button("Send").click();
    await new Promise((r) => setTimeout(r, 50));
    expect(sent("api_send")).toHaveLength(0);
    arrive();
    await opening;
    await until(() => expect(document.querySelector('[role="dialog"]')?.textContent).toContain("pm.variables.set"));
    expect(sent("api_send")).toHaveLength(0);
  });
  it("a list that cannot be read does not hold back the send", async () => {
    await open("ar-refund", "a-pay");
    vi.spyOn(useApi(), "ensureTree").mockRejectedValue({ code: "io", message: "", detail: null });
    button("Send").click();
    button("Send").click();
    await until(() => expect(response().text()).toContain("200 OK"));
    expect(sent("api_send")).toHaveLength(1);
  });
  it("a failed test shows without opening the tests", async () => {
    await open("ar-cancel");
    button("Send").click();
    await until(() => expect(response().text()).toContain("1 test failed"));
    expect(response().text()).toContain("Tests0/1");
  });
  it("an empty address does not send", async () => {
    await open(null);
    button("New request").click();
    await until(() => expect(address()).toBeTruthy());
    button("Send").click();
    expect(sent("api_send")).toHaveLength(0);
  });
});

describe("local files", () => {
  const notChosen = () => Object.assign(handlers, { api_send: () => ({ sent: { method: "POST", url: "", headers: [], body: null, bodySize: 0 }, response: null, failure: { phase: "preparing", error: { code: "permissionDenied", message: "m", detail: "fileNotChosen" }, certificate: null, address: null }, tests: [], logs: [], scriptErrors: [], skipped: false, scriptsBlocked: false, visualizer: false, unresolved: [] }) });
  it("one that was not chosen here is asked for, and choosing it tells the core", async () => {
    notChosen();
    Object.assign(handlers, { "plugin:dialog|open": () => "C:/here/body.bin", api_files_allow: () => null });
    await open(null, "a-cat", { open: [{ requestId: null, draft: { ...core.control.request("ar-product"), id: "", body: { ...core.control.request("ar-product").body, mode: "file", filePath: "D:/other/body.bin" } } }] });
    button("Send").click();
    await until(() => expect(response().text()).toContain("Choose the file again"));
    button("Choose file").click();
    await until(() => expect(sent("api_files_allow")).toEqual([{ collectionId: "a-cat", paths: ["C:/here/body.bin"] }]));
    await until(() => expect(pane.get('[aria-label="Request"]').text()).toContain("C:/here/body.bin"));
  });
  it("closing the dialog changes nothing", async () => {
    notChosen();
    Object.assign(handlers, { "plugin:dialog|open": () => null });
    await open(null, "a-cat", { open: [{ requestId: null, draft: { ...core.control.request("ar-product"), id: "", body: { ...core.control.request("ar-product").body, mode: "file", filePath: "D:/other/body.bin" } } }] });
    button("Send").click();
    await until(() => expect(button("Choose file")).toBeTruthy());
    button("Choose file").click();
    await until(() => expect(sent("plugin:dialog|open")).toHaveLength(1));
    expect(sent("api_files_allow")).toEqual([]);
    expect(pane.get('[aria-label="Request"]').text()).toContain("D:/other/body.bin");
  });
});

describe("tabs", () => {
  it("a click in the tree opens it once, and an unused tab gives its place", async () => {
    await open(null);
    button("New request").click();
    await until(() => expect(tabs()).toHaveLength(1));
    for (let i = 0; i < 2; i++) await row("Health").trigger("click");
    await until(() => expect(tabs()).toEqual(["GETHealth"]));
  });
  it("closing with edits asks; discarding forgets the draft as well", async () => {
    await open("ar-orders");
    await type("changed");
    await until(() => expect(core.control.draft("ar-orders")?.url).toBe("changed"));
    const close = () => pane.get('[aria-label="Open requests"] > div').trigger("auxclick", { button: 1 });
    await close();
    await until(() => expect(button("Don't save")).toBeTruthy());
    button("Cancel").click();
    await until(() => expect(document.querySelector('[role="dialog"]')).toBeNull());
    expect(tabs()).toHaveLength(1);
    await close();
    await until(() => expect(button("Don't save")).toBeTruthy());
    button("Don't save").click();
    await until(() => expect(tabs()).toHaveLength(0));
    expect(core.control.draft("ar-orders")).toBeNull();
    expect(core.control.request("ar-orders").url).not.toBe("changed");
  });
  it("closing the pane does not ask about saved requests, whose edits stay in the core", async () => {
    const register = vi.spyOn(useTabs(), "register");
    await open("ar-orders");
    await type("kept");
    expect(await register.mock.calls[0][1].canClose!([])).toBe(true);
    expect(core.control.draft("ar-orders")?.url).toBe("kept");
  });
  it("closing the pane stops at a new request, until it is saved or given up", async () => {
    const register = vi.spyOn(useTabs(), "register");
    await open(null);
    button("New request").click();
    await until(() => expect(address()).toBeTruthy());
    await type("https://new.example.com/x");
    const stay = register.mock.calls[0][1].canClose!([]);
    await until(() => expect(button("Don't save")).toBeTruthy());
    button("Cancel").click();
    expect(await stay).toBe(false);
    const go = register.mock.calls[0][1].canClose!([]);
    await until(() => expect(button("Don't save")).toBeTruthy());
    button("Don't save").click();
    expect(await go).toBe(true);
  });
  it("the workspace keeps new requests without the secrets typed in them", async () => {
    await open(null, "a-shop", { open: [{ requestId: null, draft: { ...core.control.request("ar-health"), id: "", auth: { kind: "bearer", params: { token: { value: "typed-token", secretId: null, credential: null } }, extra: {} } } }] });
    const register = vi.spyOn(useTabs(), "register");
    pane.unmount();
    document.body.innerHTML = "";
    await open(null, "a-shop", { open: [{ requestId: null, draft: { ...core.control.request("ar-health"), id: "", auth: { kind: "bearer", params: { token: { value: "typed-token", secretId: null, credential: null } }, extra: {} } } }] });
    const text = JSON.stringify(register.mock.calls[0][1].snapshot!());
    expect(text).toContain("/health");
    expect(text).not.toContain("typed-token");
  });
  it("what was not saved survives the lock", async () => {
    await open(null);
    button("New request").click();
    await until(() => expect(address()).toBeTruthy());
    await type("https://unsaved.example.com/x");
    useVault().status = { state: "locked", keychainAvailable: true, keychainEnabled: true };
    pane.unmount();
    document.body.innerHTML = "";
    await open(null);
    expect(address().value).toBe("https://unsaved.example.com/x");
  });
});

describe("tree", () => {
  it("F2 renames, and the edits of the request are not lost", async () => {
    await open("ar-orders");
    await type("edited");
    const item = row("List orders");
    vi.spyOn(useUi(), "prompt").mockResolvedValue("All orders");
    await item.trigger("keydown", { key: "F2" });
    await until(() => expect(core.control.request("ar-orders").name).toBe("All orders"));
    await until(() => expect(tabs()).toEqual(["GETAll orders"]));
    expect(address().value).toBe("edited");
    expect(core.control.request("ar-orders").url).not.toBe("edited");
  });
  it("deleting asks first, and closes the tab", async () => {
    await open("ar-health");
    const confirm = vi.spyOn(useUi(), "confirm").mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    await row("Health").trigger("keydown", { key: "Delete" });
    expect(confirm).toHaveBeenCalledOnce();
    expect(() => core.control.request("ar-health")).not.toThrow();
    await row("Health").trigger("keydown", { key: "Delete" });
    await until(() => expect(tabs()).toHaveLength(0));
    expect(() => core.control.request("ar-health")).toThrow();
  });
  it("the filter finds inside closed folders", async () => {
    await open(null);
    expect(row("Import customers")).toBeUndefined();
    await pane.get('input[aria-label="Filter requests"]').setValue("import");
    await until(() => expect(row("Import customers")).toBeTruthy());
  });
  it("says when the folder of the collection is gone", async () => {
    await open("ar-products", "a-cat");
    core.control.linkGone("a-cat");
    await until(() => expect(button("Locate the folder")).toBeTruthy());
  });
});
