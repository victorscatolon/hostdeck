import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { usePrefs } from "@/stores/prefs";
import { useTabs } from "@/stores/tabs";
import { useUpdates } from "@/stores/updates";

const HOUR = 3_600_000;
let calls: string[] = [];
let handlers: Record<string, () => unknown> = {};
const count = (cmd: string) => calls.filter((c) => c === cmd).length;
const CHECK = "plugin:updater|check";
const INSTALL = "plugin:updater|install";
const RESTART = "plugin:process|restart";

beforeEach(() => {
  vi.useFakeTimers();
  setActivePinia(createPinia());
  calls = [];
  handlers = {
    updates_enabled: () => true,
    update_prepare: () => false,
    [CHECK]: () => ({ rid: 1, currentVersion: "0.1.0", version: "0.2.0", body: "", rawJson: {} }),
    "plugin:updater|download": () => 2,
  };
  mockIPC((cmd) => {
    calls.push(cmd);
    return handlers[cmd]?.();
  });
});
afterEach(() => {
  clearMocks();
  vi.clearAllTimers();
  vi.useRealTimers();
});

describe("automatic check", () => {
  it("runs on opening and once a day", async () => {
    handlers[CHECK] = () => null;
    await useUpdates().start();
    expect(count(CHECK)).toBe(1);
    await vi.advanceTimersByTimeAsync(23 * HOUR);
    expect(count(CHECK)).toBe(1);
    await vi.advanceTimersByTimeAsync(2 * HOUR);
    expect(count(CHECK)).toBe(2);
  });
  it("does not use the network when turned off", async () => {
    usePrefs().value.checkUpdates = false;
    await useUpdates().start();
    await vi.advanceTimersByTimeAsync(48 * HOUR);
    expect(count(CHECK)).toBe(0);
  });
  it("does not use the network in a build without a server", async () => {
    handlers.updates_enabled = () => false;
    await useUpdates().start();
    await vi.advanceTimersByTimeAsync(48 * HOUR);
    expect(count(CHECK)).toBe(0);
  });
  it("stays silent on failure and tries again soon; a manual check shows the error", async () => {
    handlers[CHECK] = () => {
      throw new Error("offline");
    };
    const updates = useUpdates();
    await updates.start();
    expect(updates.error).toBeNull();
    await vi.advanceTimersByTimeAsync(HOUR);
    expect(count(CHECK)).toBeGreaterThan(1);
    await updates.look();
    expect(updates.error?.message).toBe("offline");
  });
});

describe("installation", () => {
  it("an unsaved edit holds it back, before the core closes", async () => {
    const updates = useUpdates();
    await updates.start();
    await updates.download();
    expect(updates.state).toBe("ready");
    const tabs = useTabs();
    const id = tabs.open({ kind: "settings" });
    tabs.register(id, { canClose: () => false });
    await updates.install();
    expect(count("update_prepare") + count(INSTALL)).toBe(0);
    tabs.register(id, { canClose: () => true });
    await updates.install();
    expect(calls.slice(-3)).toEqual(["update_prepare", INSTALL, RESTART]);
  });
  it("a later check keeps what was downloaded", async () => {
    const updates = useUpdates();
    await updates.start();
    await updates.download();
    await vi.advanceTimersByTimeAsync(25 * HOUR);
    expect([count(CHECK), updates.state]).toEqual([1, "ready"]);
  });
  it("if the installer fails, only a closed core requires a restart", async () => {
    handlers[INSTALL] = () => {
      throw new Error("denied");
    };
    const updates = useUpdates();
    await updates.start();
    await updates.download();
    await updates.install();
    expect([updates.state, updates.error?.message]).toEqual(["ready", "denied"]);
    handlers.update_prepare = () => true;
    await updates.install();
    expect([updates.state, count(RESTART)]).toEqual(["restart", 0]);
  });
});
