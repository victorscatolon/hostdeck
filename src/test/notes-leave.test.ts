import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { discardNote, openNoteDoc } from "@/lib/notes/doc";
import { useUi } from "@/stores/ui";
import { useUpdates } from "@/stores/updates";
import { useVault } from "@/stores/vault";

let failing = true;
let calls: string[] = [];
beforeEach(async () => {
  setActivePinia(createPinia());
  calls = [];
  mockIPC((cmd) => {
    calls.push(cmd);
    if (cmd === "vault_status") return { state: "unlocked" };
    if (cmd === "updates_enabled") return true;
    if (cmd === "update_prepare") return false;
    if (cmd === "plugin:updater|check") return { rid: 1, currentVersion: "0.1.0", version: "0.2.0", body: "", rawJson: {} };
    if (cmd === "plugin:updater|download") return 2;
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
  it("saves the notes first, and asks when it cannot, before the core closes", async () => {
    const doc = openNoteDoc("a");
    await vi.waitFor(() => expect(doc.status.value).toBe("saved"));
    doc.set("typed", {});
    const updates = useUpdates();
    await updates.look();
    await updates.download();
    expect(updates.state).toBe("ready");

    const refused = updates.install();
    const ui = useUi();
    await vi.waitFor(() => expect(ui.dialogs).toHaveLength(1));
    (ui.dialogs[0].props as { resolve: (v: boolean) => void }).resolve(false);
    ui.close(ui.dialogs[0].id);
    await refused;
    expect(calls).not.toContain("update_prepare");

    failing = false;
    calls = [];
    await updates.install();
    expect(calls.indexOf("note_save")).toBeGreaterThanOrEqual(0);
    expect(calls.indexOf("note_save")).toBeLessThan(calls.indexOf("update_prepare"));
    expect(calls).toContain("plugin:updater|install");
    doc.release();
  });
});
