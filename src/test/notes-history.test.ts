import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { flushPromises, shallowMount } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { i18n } from "@/i18n";
import HistoryDialog from "@/dialogs/notes/HistoryDialog.vue";
import { discardNote, openNoteDoc } from "@/lib/notes/doc";

let calls: string[] = [];
let failing = "";
beforeEach(() => {
  setActivePinia(createPinia());
  calls = [];
  failing = "";
  mockIPC((cmd, args) => {
    const { body } = args as { body?: string };
    calls.push(body === undefined ? cmd : `${cmd}:${body}`);
    if (cmd === failing) throw Object.assign(new Error(), { code: "io" });
    if (cmd === "note_get") return { meta: { id: "h", name: "H", updatedAt: 0 }, body: "saved", revision: "1" };
    if (cmd === "note_versions") return [{ id: "v", at: 1, size: 3 }];
    if (cmd === "note_version") return "old";
    if (cmd === "note_save") return { revision: "2", updatedAt: 1 };
    return undefined;
  });
});
afterEach(() => {
  discardNote("h");
  clearMocks();
});
async function restore(before: () => void) {
  const doc = openNoteDoc("h");
  await vi.waitFor(() => expect(doc.status.value).toBe("saved"));
  const UiDialog = { template: "<div><slot /><slot name='footer' /></div>" };
  const w = shallowMount(HistoryDialog, { props: { noteId: "h" }, global: { plugins: [i18n], stubs: { UiDialog } } });
  await vi.waitFor(() => expect(w.find("button.btn-primary").attributes("disabled")).toBeUndefined());
  doc.set("typed", {});
  calls = [];
  before();
  await w.get("button.btn-primary").trigger("click");
  await flushPromises();
  await flushPromises();
  const text = doc.body.value;
  const closed = !!w.emitted("close");
  w.unmount();
  doc.release();
  return { text, closed };
}

describe("restoring a version", () => {
  it("keeps the current text as a version before replacing it", async () => {
    expect(await restore(() => undefined)).toEqual({ text: "old", closed: true });
    expect(calls.slice(0, 3)).toEqual(["note_save:typed", "note_version_keep", "note_save:old"]);
  });
  it.each(["note_save", "note_version_keep"])("changes nothing when %s fails", async (cmd) => {
    expect(await restore(() => (failing = cmd))).toEqual({ text: "typed", closed: false });
    expect(calls).not.toContain("note_save:old");
  });
});
