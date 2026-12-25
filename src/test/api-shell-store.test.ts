import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { ApiCollection } from "@/ipc/bindings/ApiCollection";
import type { ApiEnvironment } from "@/ipc/bindings/ApiEnvironment";
import type { Host } from "@/ipc/bindings/Host";
import { collectionMenu, newRequest, openApi, openRequest, selectEnvironment } from "@/lib/api/collections/actions";
import { newApiCollection, newApiEnvironment, newApiRequest, parseApiRequest } from "@/lib/api/collections/defaults";
import { leaves, type PaneSpec } from "@/lib/layout";
import { newHost } from "@/lib/defaults";
import { forgetNotes } from "@/lib/notes/lock";
import { parseLayout } from "@/lib/workspace";
import { useApi } from "@/stores/api";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

type Args = Record<string, unknown>;
const collection = (id: string, patch: Partial<ApiCollection> = {}): ApiCollection => ({ ...newApiCollection(), id, name: id, ...patch });
const environment = (id: string, patch: Partial<ApiEnvironment> = {}): ApiEnvironment => ({ ...newApiEnvironment(), id, name: id, ...patch });
let calls: [string, Args][];
let handlers: Record<string, (a: Args) => unknown>;
const sent = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);
const flush = () => new Promise((done) => setTimeout(done, 0));

beforeEach(async () => {
  setActivePinia(createPinia());
  calls = [];
  const active = new Map<string, string | null>([["shop", "prod"]]);
  handlers = {
    api_collections: () => [collection("shop"), collection("beta", { environment: "staging" })],
    api_environments: () => [environment("globals", { global: true }), environment("prod", { environment: "production" }), environment("own", { collectionId: "beta" })],
    api_local_get: (a) => ({ environmentId: active.get(String(a.collectionId)) ?? null, values: {}, trustedCerts: {}, drafts: [] }),
    api_environment_select: (a) => void active.set(String(a.collectionId), a.environmentId as string | null),
    api_tree: () => ({ folders: [], requests: [], examples: [], problems: [] }),
    api_variables: () => [],
    api_collection_save: (a) => ({ ...(a.value as ApiCollection), id: (a.value as ApiCollection).id || "made" }),
  };
  mockIPC((cmd, args) => {
    calls.push([cmd, args as Args]);
    return handlers[cmd]?.(args as Args);
  });
  await useApi().load();
});
afterEach(clearMocks);

describe("store", () => {
  it("offers the environments of everybody and of the collection, never the globals", () => {
    const api = useApi();
    expect(api.environmentsOf("shop").map((e) => e.id)).toEqual(["prod"]);
    expect(api.environmentsOf("beta").map((e) => e.id).sort()).toEqual(["own", "prod"]);
    expect(api.globals?.id).toBe("globals");
  });
  it("is production by the environment, the collection or the host", () => {
    const api = useApi();
    expect(api.envOf("shop")).toBe("production");
    expect(api.envOf("beta")).toBe("staging");
    const host: Host = { ...newHost(), id: "h", environment: "production" };
    useEntities().lists.host = [host];
    api.selectHost("beta", "h");
    expect(api.envOf("beta")).toBe("production");
    expect(api.callHost("beta")).toBe("h");
    api.selectHost("beta", null);
    expect(api.envOf("beta")).toBe("staging");
  });
  it("goes back to the environment before when the change fails", async () => {
    handlers.api_environment_select = () => Promise.reject(Object.assign(new Error("disk"), { code: "io", detail: null }));
    await selectEnvironment("shop", null);
    expect(useApi().activeEnvironment("shop")?.id).toBe("prod");
    expect(useUi().toasts.length).toBe(1);
  });
  it("forgets everything on locking, also what was on its way", async () => {
    const api = useApi();
    let answer: (v: unknown) => void = () => undefined;
    handlers.api_tree = () => new Promise((done) => (answer = done));
    const waiting = api.loadTree("shop");
    await flush();
    forgetNotes();
    answer({ folders: [], requests: [], examples: [], problems: [] });
    await waiting;
    expect(api.collections).toEqual([]);
    expect(api.environments).toEqual([]);
    expect(api.treeOf("shop")).toBeUndefined();
  });
  it("keeps the answer to the last question when an older one arrives later", async () => {
    const api = useApi();
    const answers: ((v: unknown) => void)[] = [];
    handlers.api_tree = () => new Promise((done) => answers.push(done));
    const both = [api.loadTree("shop"), api.loadTree("shop")];
    await flush();
    const tree = (name: string) => ({ folders: [{ name }], requests: [], examples: [], problems: [] });
    answers[1](tree("new"));
    answers[0](tree("old"));
    await Promise.all(both);
    expect(api.treeOf("shop")?.folders[0].name).toBe("new");
  });
  it("asks for the variables once per change", async () => {
    const api = useApi();
    api.variablesFor("shop", null);
    api.variablesFor("shop", null);
    await flush();
    api.variablesFor("shop", null);
    expect(sent("api_variables")).toHaveLength(1);
    await api.changed({ collections: ["shop"], environments: false });
    api.variablesFor("shop", null);
    await flush();
    expect(sent("api_variables")).toHaveLength(2);
  });
});

describe("actions", () => {
  const panes = () => useTabs().tabs.flatMap((x) => leaves(x.root)).map((l) => l.pane).filter((p): p is Extract<PaneSpec, { kind: "api" }> => p.kind === "api");
  it("uses one pane per collection and adds the request to it", () => {
    openApi("shop");
    openRequest("shop", "r1");
    openRequest("shop", "r2");
    openRequest("shop", "r1");
    openApi("beta");
    expect(panes().map((p) => [p.collectionId, p.open.map((o) => o.requestId), p.active])).toEqual([["shop", ["r1", "r2"], 0], ["beta", [], 0]]);
  });
  it("creates a collection for the first request, through the host asked", async () => {
    handlers.api_collections = () => [];
    await useApi().load();
    await newRequest({ url: "http://localhost" }, "h");
    expect(sent("api_collection_save")).toHaveLength(1);
    expect(panes()[0]).toMatchObject({ collectionId: "made", open: [{ requestId: null, draft: { url: "http://localhost", id: "" } }] });
    expect(useApi().callHost("made")).toBe("h");
  });
  it("does nothing when no collection is chosen", async () => {
    const made = newRequest();
    await flush();
    const dialog = useUi().dialogs.at(-1)!;
    expect(dialog.name).toBe("notesPick");
    (dialog.props as { resolve: (id: string | null) => void }).resolve(null);
    await made;
    expect(panes()).toEqual([]);
  });
  it("only leaves on what works when the folder is gone", () => {
    const gone = collection("x", { link: { path: "/gone", error: { code: "notFound", message: "", detail: null } } });
    const on = collectionMenu(gone).flatMap((i) => ("run" in i && i.run && !i.disabled ? [i.label] : []));
    expect(on).toContain("Locate the folder");
    expect(on).toContain("Remove from the list");
    expect(on).not.toContain("Run collection");
    expect(on).not.toContain("Edit");
  });
});

describe("session", () => {
  const read = (pane: unknown) => {
    const layout = parseLayout({ version: 1, active: 0, tabs: [{ root: { type: "leaf", id: "l", pane } }] });
    return layout?.tabs[0] && leaves(layout.tabs[0].root)[0].pane;
  };
  it("brings back the requests and refuses what is damaged", () => {
    const draft = { ...newApiRequest("shop"), url: "https://a.example" };
    expect(read({ kind: "api", collectionId: "shop", open: [{ requestId: "r" }, { requestId: null, draft }, { requestId: null }, 7], active: 99 })).toMatchObject({ kind: "api", open: [{ requestId: "r" }, { requestId: null, draft: { url: "https://a.example" } }] });
    expect(read({ kind: "api" })).toBeUndefined();
    expect(read({ kind: "apiRun", collectionId: "shop", items: [{ id: "a", folder: true }, { id: 3 }] })).toEqual({ kind: "apiRun", collectionId: "shop", items: [{ id: "a", folder: true }] });
  });
  it("completes a draft of another version", () => {
    const r = parseApiRequest({ method: "PUT", url: 4, headers: "x" }, "shop");
    expect(r).toMatchObject({ method: "PUT", url: "", headers: [], collectionId: "shop" });
  });
});
