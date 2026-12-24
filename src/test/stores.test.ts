import { mockIPC, clearMocks } from "@tauri-apps/api/mocks";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TransferInfo } from "@/ipc/bindings/TransferInfo";
import { newDb, newHost } from "@/lib/defaults";
import { saveWithSecrets, secretDraft } from "@/lib/secrets";
import { TerminalSession } from "@/lib/terminal-session";
import { useEntities } from "@/stores/entities";
import { useKeymap } from "@/stores/keymap";
import { usePrefs } from "@/stores/prefs";
import { DECK_TAB, useTabs } from "@/stores/tabs";
import { useTransfers } from "@/stores/transfers";
import { useUi } from "@/stores/ui";

type Args = Record<string, unknown>;
let calls: [string, Args][] = [];
let handlers: Record<string, (a: Args) => unknown> = {};

beforeEach(() => {
  setActivePinia(createPinia());
  calls = [];
  handlers = {};
  localStorage.clear();
  mockIPC((cmd, args) => {
    calls.push([cmd, args as Args]);
    return handlers[cmd]?.(args as Args);
  });
});
afterEach(() => clearMocks());
const sent = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);

describe("abas", () => {
  it("deck não fecha nem divide; dividir ali abre outra aba", async () => {
    const tabs = useTabs();
    tabs.open({ kind: "settings" }, "row");
    expect(tabs.tabs).toHaveLength(2);
    await tabs.closeTab(DECK_TAB);
    expect(tabs.tabs).toHaveLength(2);
  });
  it("painel com alteração não salva segura o fechamento", async () => {
    const tabs = useTabs();
    const id = tabs.open({ kind: "settings" });
    tabs.register(id, { canClose: () => false });
    expect(await tabs.closeTab(tabs.active.id)).toBe(false);
    tabs.register(id, { canClose: () => Promise.resolve(true) });
    expect(await tabs.closeTab(tabs.active.id)).toBe(true);
    expect(tabs.activeId).toBe(DECK_TAB);
  });
  it("tela única é reaproveitada e o snapshot usa o estado vivo", () => {
    const tabs = useTabs();
    tabs.openSingleton("sync");
    tabs.openSingleton("sync");
    expect(tabs.tabs).toHaveLength(2);
    const id = tabs.open({ kind: "database", connectionId: "d", queries: [] });
    tabs.register(id, { snapshot: () => ({ kind: "database", connectionId: "d", queries: [{ title: "Q", sql: "select 1", savedQueryId: null }] }) });
    expect(JSON.stringify(tabs.snapshot())).toContain("select 1");
  });
  it("fechar o último painel fecha a aba; mover nunca passa o deck", async () => {
    const tabs = useTabs();
    const a = tabs.open({ kind: "settings" });
    const b = tabs.open({ kind: "sync" });
    tabs.move(tabs.tabs[2].id, 0);
    expect(tabs.tabs.map((x) => x.activeLeaf).slice(1)).toEqual([b, a]);
    await tabs.closeLeaf(a);
    expect(tabs.tabs).toHaveLength(2);
  });
});

describe("transferências", () => {
  const t = (state: TransferInfo["state"]): TransferInfo => ({ id: "1", source: { side: { type: "local" }, path: "/a" }, target: { side: { type: "local" }, path: "/b" }, state, totalBytes: 1, doneBytes: 0, totalFiles: 1, doneFiles: 0, currentFile: null, bytesPerSecond: 0, etaSeconds: null, error: null });
  it("avisa o fim uma única vez e abre a fila em conflito", () => {
    const store = useTransfers();
    const done = vi.fn();
    const off = store.onDone(done);
    store.apply([t("done")]);
    expect(done).not.toHaveBeenCalled();
    store.apply([t("running")]);
    store.apply([t("done")]);
    store.apply([t("done")]);
    expect(done).toHaveBeenCalledTimes(1);
    off();
    expect(useUi().dockOpen).toBe(false);
    store.apply([t("conflict")]);
    expect(useUi().dockOpen).toBe(true);
  });
});

describe("cadastros", () => {
  it("banco atrás de host de produção é produção", async () => {
    handlers.entity_list = ({ kind }) =>
      kind === "host" ? [{ ...newHost(), id: "h", environment: "production" }] : kind === "dbConnection" ? [{ ...newDb(), id: "d", hostId: "h", environment: "dev" }] : [];
    const entities = useEntities();
    await entities.loadAll();
    expect(entities.dbEnv("d")).toBe("production");
    expect(entities.dbEnv("x")).toBe("none");
  });
  it("falha ao salvar apaga os segredos novos e mantém os antigos", async () => {
    handlers.secret_set = ({ id }) => id ?? "novo";
    const drafts = [{ ...secretDraft(null), value: "a" }, { ...secretDraft("velho"), value: "b" }, { ...secretDraft("sai"), removed: true }];
    await expect(saveWithSecrets(drafts, () => Promise.reject(new Error("x")))).rejects.toThrow();
    expect(sent("secret_delete")).toEqual([{ id: "novo" }]);
    calls = [];
    await saveWithSecrets(drafts, (ids) => (expect(ids).toEqual(["novo", "velho", null]), Promise.resolve()));
    expect(sent("secret_delete")).toEqual([{ id: "sai" }]);
    expect(drafts.every((d) => d.value === "")).toBe(true);
  });
});

describe("preferências e atalhos", () => {
  it("desfaz a mudança que o núcleo recusou", async () => {
    const prefs = usePrefs();
    const before = prefs.value.theme;
    handlers.preferences_set = () => {
      throw new Error("x");
    };
    await expect(prefs.update({ theme: before === "dark" ? "light" : "dark" })).rejects.toThrow();
    expect(prefs.value.theme).toBe(before);
  });
  it("guarda só o que difere do padrão e aponta conflito", async () => {
    const keymap = useKeymap();
    expect(new Set(Object.values(keymap.combos)).size).toBe(Object.keys(keymap.combos).length);
    await keymap.assign("lock", "Mod+K");
    expect(keymap.conflictOf("lock")).toBe("palette");
    await keymap.assign("lock", "Mod+Shift+X");
    expect(sent("keymap_set").at(-1)).toEqual({ value: {} });
  });
});

describe("sessão de terminal", () => {
  const size = { cols: 80, rows: 24 };
  const sink = () => ({ write: vi.fn(), event: vi.fn(), failed: vi.fn() });
  it("mantém a ordem da digitação com um envio por vez", async () => {
    const releases: (() => void)[] = [];
    handlers.terminal_open = () => "t1";
    handlers.terminal_write = () => new Promise<void>((r) => releases.push(r));
    const s = new TerminalSession(sink(), size);
    s.write("a");
    await s.open({ type: "local", cwd: null });
    s.write("b");
    s.write("c");
    await vi.waitFor(() => expect(releases).toHaveLength(1));
    releases[0]();
    await vi.waitFor(() => expect(sent("terminal_write").map((w) => w.data)).toEqual(["a", "bc"]));
  });
  it("fechar durante a conexão encerra a sessão que chegar", async () => {
    let opened: (id: string) => void = () => undefined;
    handlers.terminal_open = () => new Promise<string>((r) => (opened = r));
    const s = new TerminalSession(sink(), size);
    const pending = s.open({ type: "local", cwd: null });
    await vi.waitFor(() => expect(sent("terminal_open")).toHaveLength(1));
    s.close();
    opened("t9");
    await pending;
    expect(sent("terminal_close")).toEqual([{ id: "t9" }]);
  });
});
