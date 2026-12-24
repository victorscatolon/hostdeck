import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import { discardNote, flushNoteDocs, lockNoteDocs, noteDocsChanged, openNoteDoc, unlockNoteDocs, unsavedNotes } from "@/lib/notes/doc";

const meta = (id: string): NoteMeta => ({ id, notebookId: "b", folderId: null, name: id, path: id, format: "markdown", createdAt: 0, updatedAt: 0, trashedAt: null, size: 0, tags: [], aliases: [] });
/** The core rejects with an object that has the code. */
const failure = (code: string) => Object.assign(new Error(), { code });
let vault = new Map<string, string>();
let saves: string[] = [];
let gets = 0;
let locked = false;
let broken = false;
/** Holds the writes until it is called. */
let gate: Promise<void> | null = null;
/** Each test uses its own note, because the documents outlive the panes. */
let n = 0;
let id = "";
const settle = () => vi.advanceTimersByTimeAsync(0);
const view = {};

beforeEach(() => {
  vi.useFakeTimers();
  id = `note${n++}`;
  vault = new Map([[id, "one\ntwo\nthree"]]);
  saves = [];
  gets = 0;
  locked = broken = false;
  gate = null;
  mockIPC(async (cmd, args) => {
    const a = args as { id: string; body: string; revision: string };
    if (locked) throw failure("vaultLocked");
    if (cmd === "note_get") {
      gets++;
      if (!vault.has(a.id)) throw failure("notFound");
      return { meta: meta(a.id), body: vault.get(a.id), revision: `r:${vault.get(a.id)}` };
    }
    if (gate) await gate;
    if (broken) throw failure("io");
    if (`r:${vault.get(a.id)}` !== a.revision) throw failure("remoteChanged");
    vault.set(a.id, a.body);
    saves.push(a.body);
    return { revision: `r:${a.body}`, updatedAt: 1 };
  });
});
afterEach(() => {
  discardNote(id);
  unlockNoteDocs();
  vi.useRealTimers();
  clearMocks();
});

describe("shared document", () => {
  it("loads once, reaches the other panes and saves a second after the last edit", async () => {
    const [a, b] = [openNoteDoc(id), openNoteDoc(id)];
    const seen: string[] = [];
    const own: string[] = [];
    const other = {};
    a.onChange(view, (t) => own.push(t));
    b.onChange(other, (t) => seen.push(t));
    a.set("too early", view);
    await settle();
    expect(gets).toBeLessThanOrEqual(2);
    expect(a.status.value).toBe("saved");
    a.set("x", view);
    a.set("xy", view);
    expect(seen).toEqual(["one\ntwo\nthree", "x", "xy"]);
    expect(own).toEqual(["one\ntwo\nthree"]);
    expect(b.status.value).toBe("dirty");
    await vi.advanceTimersByTimeAsync(900);
    expect(saves).toEqual([]);
    await vi.advanceTimersByTimeAsync(200);
    expect(saves).toEqual(["xy"]);
    expect(b.status.value).toBe("saved");
    a.release();
    b.release();
  });
  it("saves at most five seconds after the first edit of continuous typing", async () => {
    const d = openNoteDoc(id);
    await settle();
    for (let i = 0; i < 11; i++) {
      d.set(`t${i}`, view);
      await vi.advanceTimersByTimeAsync(500);
    }
    expect(saves).toHaveLength(1);
    d.release();
  });
  it("has one write in flight, and flush includes what was typed meanwhile", async () => {
    const d = openNoteDoc(id);
    await settle();
    let open = () => {};
    gate = new Promise((r) => (open = r));
    d.set("a", view);
    const done = d.flush();
    await settle();
    expect(d.status.value).toBe("saving");
    d.set("ab", view);
    expect(saves).toEqual([]);
    open();
    expect(await done).toBe(true);
    expect(saves).toEqual(["a", "ab"]);
    d.release();
  });
  it("joins a change from the sync with what is being typed", async () => {
    const d = openNoteDoc(id);
    await settle();
    const seen: string[] = [];
    d.onChange(view, (t) => seen.push(t));
    d.set("ONE\ntwo\nthree", view);
    vault.set(id, "one\ntwo\nthree\nfour");
    noteDocsChanged([id]);
    await settle();
    expect(d.body.value).toBe("ONE\ntwo\nthree\nfour");
    expect(seen).toEqual(["ONE\ntwo\nthree\nfour"]);
    await d.flush();
    expect(vault.get(id)).toBe("ONE\ntwo\nthree\nfour");
    d.release();
  });
  it("merges when the save finds another text", async () => {
    const d = openNoteDoc(id);
    await settle();
    d.set("ONE\ntwo\nthree", view);
    vault.set(id, "one\ntwo\nTHREE");
    expect(await d.flush()).toBe(true);
    expect(vault.get(id)).toBe("ONE\ntwo\nTHREE");
    d.release();
  });
  it.each(["mine", "theirs"] as const)("keeps both texts in a conflict, until %s is chosen", async (keep) => {
    const d = openNoteDoc(id);
    await settle();
    d.set("MINE\ntwo\nthree", view);
    vault.set(id, "THEIRS\ntwo\nthree");
    expect(await d.flush()).toBe(false);
    expect(d.status.value).toBe("conflict");
    expect(d.theirs.value).toBe("THEIRS\ntwo\nthree");
    d.set("MINE 2\ntwo\nthree", view);
    await vi.advanceTimersByTimeAsync(20_000);
    expect(saves).toEqual([]);
    await d.resolve(keep);
    expect(d.status.value).toBe("saved");
    expect(d.theirs.value).toBeNull();
    expect(vault.get(id)).toBe(keep === "mine" ? "MINE 2\ntwo\nthree" : "THEIRS\ntwo\nthree");
    d.release();
  });
  it("saves on the last release and then forgets the text", async () => {
    const d = openNoteDoc(id);
    await settle();
    d.set("bye", view);
    d.release();
    d.release();
    await settle();
    expect(saves).toEqual(["bye"]);
    vault.set(id, "new");
    const again = openNoteDoc(id);
    expect(again.body.value).toBe("");
    await settle();
    expect(again.body.value).toBe("new");
    again.release();
  });
  it("tries again after a failure and keeps the text without a pane", async () => {
    const d = openNoteDoc(id);
    await settle();
    broken = true;
    d.set("kept", view);
    expect(await d.flush()).toBe(false);
    expect(d.status.value).toBe("error");
    d.release();
    await settle();
    expect(unsavedNotes()).toEqual([{ id, name: id }]);
    broken = false;
    await vi.advanceTimersByTimeAsync(11_000);
    expect(vault.get(id)).toBe("kept");
  });
  it("waits for the vault to open again, and does not keep saved texts while it is locked", async () => {
    vault.set("clean", "secret");
    const d = openNoteDoc(id);
    const clean = openNoteDoc("clean");
    await settle();
    d.set("ONE\ntwo\nthree", view);
    locked = true;
    lockNoteDocs();
    d.release();
    clean.release();
    await settle();
    expect(await flushNoteDocs()).toBe(false);
    expect(unsavedNotes()).toHaveLength(1);
    expect(openNoteDoc("clean").body.value).toBe("");
    locked = false;
    vault.set(id, "one\ntwo\nthree\nfrom the sync");
    unlockNoteDocs();
    await settle();
    expect(vault.get(id)).toBe("ONE\ntwo\nthree\nfrom the sync");
    expect(unsavedNotes()).toEqual([]);
  });
});
