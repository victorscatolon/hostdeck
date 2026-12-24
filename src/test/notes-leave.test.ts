import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { flushPromises, mount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const app = vi.hoisted(() => ({ relaunch: vi.fn(() => Promise.resolve()), install: vi.fn(() => Promise.resolve()) }));
vi.mock("@tauri-apps/api/app", () => ({ getVersion: () => Promise.resolve("1.0.0") }));
vi.mock("@tauri-apps/plugin-process", () => ({ relaunch: app.relaunch }));
vi.mock("@tauri-apps/plugin-updater", () => ({ check: () => Promise.resolve({ version: "2.0.0", downloadAndInstall: app.install, close: () => Promise.resolve() }) }));
import AboutSection from "@/components/AboutSection.vue";
import { i18n } from "@/i18n";
import { discardNote, openNoteDoc } from "@/lib/notes/doc";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";

let failing = true;
beforeEach(async () => {
  setActivePinia(createPinia());
  mockIPC((cmd) => {
    if (cmd === "vault_status") return { state: "unlocked" };
    if (cmd === "updates_enabled") return true;
    if (cmd === "note_get") return { meta: { id: "a", name: "A", updatedAt: 0 }, body: "", revision: "1" };
    if (cmd === "note_save" && failing) throw Object.assign(new Error(), { code: "io" });
    return { revision: "2", updatedAt: 1 };
  });
  await useVault().refresh();
});
afterEach(() => {
  discardNote("a");
  clearMocks();
});

describe("leaving for an update", () => {
  it("saves the notes first, and asks when it cannot, before installing and before restarting", async () => {
    const doc = openNoteDoc("a");
    await vi.waitFor(() => expect(doc.status.value).toBe("saved"));
    doc.set("typed", {});
    const w = mount(AboutSection, { global: { plugins: [i18n] } });
    await flushPromises();
    await w.get("button").trigger("click");
    await flushPromises();
    const ui = useUi();
    await w.get("button").trigger("click");
    await vi.waitFor(() => expect(ui.dialogs).toHaveLength(1));
    (ui.dialogs[0].props as { resolve: (v: boolean) => void }).resolve(false);
    ui.close(ui.dialogs[0].id);
    await flushPromises();
    expect(app.install).not.toHaveBeenCalled();
    failing = false;
    await w.get("button").trigger("click");
    await vi.waitFor(() => expect(app.install).toHaveBeenCalledOnce());
    await flushPromises();
    failing = true;
    doc.set("typed again", {});
    await w.get("button").trigger("click");
    await vi.waitFor(() => expect(ui.dialogs).toHaveLength(1));
    expect(app.relaunch).not.toHaveBeenCalled();
    (ui.dialogs[0].props as { resolve: (v: boolean) => void }).resolve(true);
    await vi.waitFor(() => expect(app.relaunch).toHaveBeenCalledOnce());
    doc.release();
    w.unmount();
  });
});
