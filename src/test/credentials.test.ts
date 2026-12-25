import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { effectScope, nextTick, ref } from "vue";
import CredentialRow from "@/components/credentials/CredentialRow.vue";
import { i18n } from "@/i18n";
import type { Credential } from "@/ipc/bindings/Credential";
import type { Group } from "@/ipc/bindings/Group";
import { copyValue, credentialDraft, deleteCredential, deleteProject, expiryOf, findCredentials, localDay, newField, projectPaths, removeField, saveCredential, webAddress } from "@/lib/credentials";
import { newCredential, newGroup, newSnippet } from "@/lib/defaults";
import { useEphemeral } from "@/lib/use-ephemeral";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";

type Args = Record<string, unknown>;
let calls: [string, Args][] = [];
let handlers: Record<string, (a: Args) => unknown> = {};
const sent = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);
const credential = (id: string, patch: Partial<Credential> = {}): Credential => ({ ...newCredential(), id, name: id, ...patch });
const project = (id: string, parentId: string | null = null): Group => ({ ...newGroup("credential", parentId), id, name: id });

beforeEach(() => {
  setActivePinia(createPinia());
  calls = [];
  handlers = { entity_save: ({ value }) => value };
  mockIPC((cmd, args) => {
    calls.push([cmd, args as Args]);
    return handlers[cmd]?.(args as Args);
  });
});
afterEach(() => {
  vi.useRealTimers();
  clearMocks();
});

describe("expiry", () => {
  it.each([
    ["2026-03-09", "expired", -1],
    ["2026-03-10", "soon", 0],
    ["2026-03-24", "soon", 14],
    ["2026-03-25", "later", 15],
    ["2027-03-10", "later", 365],
  ])("%s on 2026-03-10 is %s", (at, state, days) => expect(expiryOf(at, "2026-03-10")).toEqual({ state, days }));
  it("ignores what is missing or not a day, and uses the local day", () => {
    expect([expiryOf(null, "2026-03-10"), expiryOf("soon", "2026-03-10")]).toEqual([null, null]);
    expect(localDay(new Date(2026, 0, 2, 23, 59))).toBe("2026-01-02");
  });
});

describe("search", () => {
  const paths = projectPaths([project("Shop"), project("Payments", "Shop"), { ...newGroup("host"), id: "h", name: "h" }]);
  const list = [
    credential("a", { name: "Mail", notes: "used by the gateway" }),
    credential("b", { name: "Gateway", groupId: "Payments", username: "acct", url: "pay.example.com", tags: ["live"], fields: [{ id: "f", label: "Webhook", secretId: "s" }] }),
    credential("c", { name: "Star", favorite: true }),
  ];
  const ids = (q: string) => findCredentials(list, q, paths).map((c) => c.id);
  it("covers name, user, address, tags, project and labels", () => {
    expect([...paths]).toEqual([["Shop", "Shop"], ["Payments", "Shop / Payments"]]);
    for (const q of ["gatew acct", "pay.example", "live", "shop payments", "webhook"]) expect(ids(q), q).toContain("b");
  });
  it("puts names before notes, and favourites first without a search", () => {
    expect(ids("gateway")).toEqual(["b", "a"]);
    expect(ids(" ")).toEqual(["c", "a", "b"]);
  });
});

it("only opens web addresses", () => {
  expect(["https://a.b/c", "example.com/x", "HTTP://localhost:3000"].map(webAddress)).toEqual(["https://a.b/c", "https://example.com/x", "HTTP://localhost:3000"]);
  expect(["", "javascript:alert(1)", "file:///c:/x", "internal server", "https://"].map(webAddress)).toEqual([null, null, null, null, null]);
});

describe("saving", () => {
  const saved = credential("k", { secretId: "v", totpSecretId: "t", fields: [{ id: "f1", label: "One", secretId: "s1" }, { id: "f2", label: "Two", secretId: "s2" }] });
  it("deletes the secret of a removed field only after the entity is saved, and drops blank rows", async () => {
    let n = 0;
    handlers.secret_set = ({ id }) => id ?? `new${++n}`;
    const d = credentialDraft(saved);
    removeField(d.fields[0]);
    d.fields.push({ ...newField(), id: "f3", label: " Three " }, newField());
    d.fields[2].secret.value = "x";
    const result = await saveCredential(saved, d, (c) => (expect(sent("secret_delete")).toEqual([]), Promise.resolve(c)));
    expect(result).toMatchObject({ secretId: "v", totpSecretId: "t", fields: [{ id: "f2", label: "Two", secretId: "s2" }, { id: "f3", label: "Three", secretId: "new1" }] });
    expect(sent("secret_delete")).toEqual([{ id: "s1" }]);
  });
  it("a failure deletes what was created and keeps what existed", async () => {
    handlers.secret_set = ({ id }) => id ?? "new";
    const d = credentialDraft(saved);
    removeField(d.fields[0]);
    d.fields.push({ ...newField(), label: "Three" });
    d.fields[2].secret.value = "x";
    await expect(saveCredential(saved, d, () => Promise.reject(new Error("x")))).rejects.toThrow();
    expect(sent("secret_delete")).toEqual([{ id: "new" }]);
  });
});

describe("actions", () => {
  it("a value that is not on this device explains itself", async () => {
    // eslint-disable-next-line @typescript-eslint/only-throw-error -- the format of the core's errors
    handlers.secret_copy = () => { throw { code: "notFound", message: "secret" }; };
    await copyValue("s");
    expect(useUi().toasts).toMatchObject([{ tone: "error", title: "This value isn't on this device" }]);
    expect(useUi().toasts[0].action).toBeDefined();
  });
  it("deleting a project moves its keys and subprojects up", async () => {
    handlers.entity_list = ({ kind }) => (kind === "group" ? [project("a"), project("b", "a"), project("c", "b")] : kind === "credential" ? [credential("k", { groupId: "b" })] : []);
    const entities = useEntities();
    await entities.loadAll();
    const done = deleteProject(project("b", "a"));
    (useUi().dialogs[0].props as unknown as { resolve: (ok: boolean) => void }).resolve(true);
    await done;
    expect([entities.lists.credential[0].groupId, entities.lists.group.map((g) => [g.id, g.parentId])]).toEqual(["a", [["a", null], ["c", "a"]]]);
  });
  it("deleting warns about the snippets that use it", async () => {
    handlers.entity_list = ({ kind }) => (kind === "snippet" ? [{ ...newSnippet(), id: "s", name: "Login", credentials: { token: { credentialId: "k", fieldId: null } } }] : []);
    await useEntities().loadAll();
    const done = deleteCredential(credential("k"));
    const { items, resolve } = useUi().dialogs[0].props as unknown as { items: string[]; resolve: (ok: boolean) => void };
    resolve(false);
    await done;
    expect([items, sent("entity_delete")]).toEqual([["Login"], []]);
  });
});

describe("revealed values", () => {
  it("an answer that arrives after hiding is thrown away", async () => {
    const shown = ref(true);
    const scope = effectScope();
    const secret = scope.run(() => useEphemeral<string>(() => shown.value))!;
    let answer: (text: string) => void = () => undefined;
    const loading = secret.load(() => new Promise((r) => (answer = r)));
    shown.value = false;
    shown.value = true;
    answer("x");
    await loading;
    expect(secret.value.value).toBeNull();
    await secret.load(() => Promise.resolve("y"));
    expect(secret.value.value).toBe("y");
    scope.stop();
    expect(secret.value.value).toBeNull();
  });
  it("the row forgets everything and stops asking for codes when hidden", async () => {
    vi.useFakeTimers({ now: 1_000_000_000_000 });
    handlers.secret_reveal = () => "hidden-value";
    handlers.credential_totp = () => ({ code: "123456", periodSecs: 30, remainingSecs: 5 });
    const w = mount(CredentialRow, { props: { credential: credential("K", { secretId: "v", totpSecretId: "t" }), today: "2026-03-10", shown: true }, global: { plugins: [i18n] } });
    expect(calls).toEqual([]);
    await w.get('[aria-label="Show K"]').trigger("click");
    await w.get('[aria-label="Show the one-time code of K"]').trigger("click");
    await flushPromises();
    expect(w.text()).toContain("hidden-value");
    expect(w.text()).toContain("123 456");
    expect(w.text()).toContain("5 s");
    await vi.advanceTimersByTimeAsync(5000);
    expect(sent("credential_totp")).toHaveLength(2);
    await w.setProps({ shown: false });
    await nextTick();
    expect(w.text()).not.toMatch(/hidden-value|123 456/);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(sent("credential_totp")).toHaveLength(2);
    await w.setProps({ shown: true });
    expect(w.text()).not.toMatch(/hidden-value|123 456/);
    w.unmount();
  });
});
