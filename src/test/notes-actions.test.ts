import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Notebook } from "@/ipc/bindings/Notebook";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import type { NotesTree } from "@/ipc/bindings/NotesTree";
import { canMove, cleanName, createNamed, linkDestination, mayCloseNote, openDaily, openLink, openNote, renameItem, topItems, trashItems } from "@/lib/notes/actions";
import { discardNote, openNoteDoc } from "@/lib/notes/doc";
import { useNotes } from "@/stores/notes";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";

type Args = Record<string, unknown>;
const notebook: Notebook = { id: "b", name: "Work", color: null, sort: 0, dailyFolder: "Daily", dailyFormat: "YYYY/YYYY-MM-DD", dailyTemplate: "Templates/Day", templatesFolder: "Templates", attachmentsFolder: "", propertyTypes: {}, bookmarks: [] };
const note = (id: string, path: string, folderId: string | null = null): NoteMeta => ({ id, notebookId: "b", folderId, name: path.split("/").at(-1) ?? "", path, format: "markdown", createdAt: 0, updatedAt: 0, trashedAt: null, size: 0, tags: [], aliases: [] });
let tree: NotesTree;
let calls: [string, Args][];
let handlers: Record<string, (a: Args) => unknown>;
const sent = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);

beforeEach(async () => {
  setActivePinia(createPinia());
  localStorage.clear();
  calls = [];
  tree = {
    folders: [{ id: "t", notebookId: "b", parentId: null, name: "Templates" }, { id: "p", notebookId: "b", parentId: null, name: "Projects" }, { id: "q", notebookId: "b", parentId: "p", name: "Old" }],
    notes: [note("day", "Templates/Day", "t"), note("a", "A"), note("x", "Projects/X", "p"), note("y", "Projects/Old/Y", "q")],
    files: [],
  };
  handlers = {
    vault_status: () => ({ state: "unlocked" }),
    notebook_list: () => [notebook],
    notes_tree: () => tree,
    note_get: (a) => ({ meta: tree.notes.find((n) => n.id === a.id), body: a.id === "day" ? "# {{title}}" : "body", revision: "1" }),
    note_folder_ensure: (a) => (a.path ? { id: `folder:${a.path as string}`, notebookId: "b", parentId: null, name: "" } : null),
    note_create: (a) => {
      const meta = note("new", String(a.name));
      tree = { ...tree, notes: [...tree.notes, meta] };
      return { meta, body: a.body, revision: "1" };
    },
    notes_resolve: () => [null],
    note_links: () => ({ outgoing: [], backlinks: [] }),
    notes_rename: () => 0,
  };
  mockIPC((cmd, args) => {
    calls.push([cmd, args as Args]);
    return handlers[cmd]?.(args as Args);
  });
  await useVault().refresh();
  await useNotes().load();
});
afterEach(() => {
  for (const id of ["a", "x", "day", "new"]) discardNote(id);
  clearMocks();
});

describe("opening notes", () => {
  it("reuses the active note pane, then one that shows it, then a new tab", async () => {
    const tabs = useTabs();
    const first = await openNote("a");
    expect(await openNote("x")).toBe(first);
    expect(tabs.tabs).toHaveLength(2);
    expect(tabs.activeLeaf?.pane).toMatchObject({ kind: "note", noteId: "x" });
    tabs.openSingleton("deck");
    expect(await openNote("x")).toBe(first);
    tabs.openSingleton("deck");
    expect(await openNote("a")).not.toBe(first);
    expect(await openNote("a", { split: "row" })).not.toBe(first);
    expect(tabs.tabs).toHaveLength(3);
  });
  it("creates the note of a missing link in the folder of its path", async () => {
    await openLink("b", "a", "Runbooks/Nginx#Restart");
    expect(sent("note_folder_ensure")).toEqual([{ notebookId: "b", path: "Runbooks" }]);
    expect(sent("note_create")[0]).toMatchObject({ folderId: "folder:Runbooks", name: "Nginx", format: "markdown" });
    await openLink("b", "a", "photo.png");
    expect(sent("note_create")).toHaveLength(1);
  });
  it("finds where a link points to", () => {
    expect(linkDestination("../Other/Note.md", "Projects/Old")).toEqual({ folder: "Projects/Other", name: "Note", format: "markdown" });
    expect(linkDestination("map.canvas", "Projects")).toEqual({ folder: "", name: "map", format: "canvas" });
    expect(linkDestination("../../../x", "a")).toEqual({ folder: "", name: "x", format: "markdown" });
    expect(linkDestination("v1.2", "")).toMatchObject({ name: "v1.2" });
    expect(linkDestination("#only", "")).toBeNull();
    expect(cleanName(" a/b: c? ")).toBe("a-b- c-");
  });
  it("creates the daily note from the template, and opens it the next time", async () => {
    await openDaily(new Date(2026, 0, 5));
    expect(sent("note_folder_ensure")).toEqual([{ notebookId: "b", path: "Daily/2026" }]);
    expect(sent("note_create")[0]).toMatchObject({ folderId: "folder:Daily/2026", name: "2026-01-05", body: "# 2026-01-05" });
    tree = { ...tree, notes: [...tree.notes, note("d", "Daily/2026/2026-01-06")] };
    await useNotes().load();
    await openDaily(new Date(2026, 0, 6));
    expect(sent("note_create")).toHaveLength(1);
  });
  it("creates by a name with folders", async () => {
    await createNamed("Projects/Plan");
    expect(sent("note_create")[0]).toMatchObject({ folderId: "folder:Projects", name: "Plan" });
  });
});

describe("organising", () => {
  it("ignores what is inside another chosen folder and never moves a folder into itself", () => {
    const [p, q, y, a] = [{ type: "folder", id: "p" }, { type: "folder", id: "q" }, { type: "note", id: "y" }, { type: "note", id: "a" }] as const;
    expect(topItems([p, q, y, a])).toEqual([p, a]);
    expect(canMove([p], "q")).toBe(false);
    expect(canMove([q], "p")).toBe(true);
    expect(canMove([p], null)).toBe(true);
  });
  it("asks about the links only when there are any", async () => {
    const ui = useUi();
    expect(await renameItem({ type: "note", id: "a" }, "B")).toBe(true);
    expect(ui.dialogs).toHaveLength(0);
    expect(sent("notes_rename")).toHaveLength(1);
    handlers.note_links = () => ({ outgoing: [], backlinks: [{ noteId: "x", matches: [], total: 1 }] });
    const asked = renameItem({ type: "note", id: "a" }, "C");
    await vi.waitFor(() => expect(ui.dialogs).toHaveLength(1));
    (ui.dialogs[0].props as { resolve: (v: boolean) => void }).resolve(false);
    expect(await asked).toBe(true);
    expect(sent("notes_rename")[1]).toMatchObject({ name: "C", updateLinks: false });
    expect(await renameItem({ type: "note", id: "a" }, "a/b")).toBe(false);
  });
  it("closes the panes of what goes to the trash, and undoes with the folders", async () => {
    const tabs = useTabs();
    await openNote("x");
    await trashItems([{ type: "folder", id: "p" }]);
    await vi.waitFor(() => expect(tabs.tabs).toHaveLength(1));
    tree = { ...tree, folders: [tree.folders[0]] };
    await useNotes().load();
    await useUi().toasts[0].action?.run();
    expect(sent("notes_restore")).toEqual([{ items: [{ type: "note", id: "x" }, { type: "note", id: "y" }] }]);
    expect(sent("notes_move")).toEqual([
      { items: [{ type: "note", id: "x" }], folderId: "folder:Projects" },
      { items: [{ type: "note", id: "y" }], folderId: "folder:Projects/Old" },
    ]);
  });
  it("asks before closing a pane whose text could not be saved", async () => {
    handlers.note_save = () => {
      throw Object.assign(new Error(), { code: "io" });
    };
    const doc = openNoteDoc("a");
    await vi.waitFor(() => expect(doc.status.value).toBe("saved"));
    doc.set("typed", {});
    const answer = mayCloseNote("a");
    const ui = useUi();
    await vi.waitFor(() => expect(ui.dialogs).toHaveLength(1));
    (ui.dialogs[0].props as { resolve: (v: boolean) => void }).resolve(false);
    expect(await answer).toBe(false);
    doc.release();
  });
});
