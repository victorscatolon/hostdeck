import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Notebook } from "@/ipc/bindings/Notebook";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import type { NotesTree } from "@/ipc/bindings/NotesTree";
import { canMove, cleanName, cleanTarget, createNamed, linkDestination, mayCloseNote, openDaily, openLink, openNote, renameItem, topItems, trashItems } from "@/lib/notes/actions";
import { discardNote, openNoteDoc } from "@/lib/notes/doc";
import { forgetNotes } from "@/lib/notes/lock";
import { relink } from "@/lib/notes/relink";
import { templateEdit } from "@/lib/notes/template-edit";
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
    folders: [{ id: "t", notebookId: "b", parentId: null, name: "Templates" }, { id: "p", notebookId: "b", parentId: null, name: "Projects" }, { id: "q", notebookId: "b", parentId: "p", name: "Old" }, { id: "e", notebookId: "b", parentId: "p", name: "Empty" }],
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
    expect(sent("note_folder_ensure").map((a) => a.path)).toEqual(["Projects", "Projects/Old", "Projects/Empty"]);
    expect(sent("notes_restore")).toEqual([
      { items: [{ type: "note", id: "x" }], folderId: "folder:Projects" },
      { items: [{ type: "note", id: "y" }], folderId: "folder:Projects/Old" },
    ]);
    expect(sent("notes_move")).toEqual([]);
  });
  it("undoes the trash of a note back to the folder it was in", async () => {
    await trashItems([{ type: "note", id: "x" }]);
    await useUi().toasts[0].action?.run();
    expect(sent("note_folder_ensure")).toEqual([]);
    expect(sent("notes_restore")).toEqual([{ items: [{ type: "note", id: "x" }], folderId: null }]);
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
  it("asks once for the panes that close together, and not while another one stays", async () => {
    handlers.note_save = () => {
      throw Object.assign(new Error(), { code: "io" });
    };
    const tabs = useTabs();
    const ui = useUi();
    const first = tabs.open({ kind: "note", noteId: "a", subpath: null });
    const second = tabs.open({ kind: "note", noteId: "a", subpath: null }, "row");
    for (const id of [first, second]) tabs.register(id, { canClose: (closing) => mayCloseNote("a", closing) });
    // Each pane opens the document twice: the frame and the view.
    const docs = [1, 2, 3, 4].map(() => openNoteDoc("a"));
    await vi.waitFor(() => expect(docs[0].status.value).toBe("saved"));
    docs[0].set("typed", {});
    await tabs.closeLeaf(second);
    expect(ui.dialogs).toHaveLength(0);
    const again = tabs.open({ kind: "note", noteId: "a", subpath: null }, "row");
    tabs.register(again, { canClose: (closing) => mayCloseNote("a", closing) });
    const closed = tabs.closeTab(tabs.active.id);
    await vi.waitFor(() => expect(ui.dialogs).toHaveLength(1));
    (ui.dialogs[0].props as { resolve: (v: boolean) => void }).resolve(true);
    ui.close(ui.dialogs[0].id);
    expect(await closed).toBe(true);
    expect(ui.dialogs).toHaveLength(0);
    expect(docs[0].body.value).toBe("body");
    docs.forEach((d) => d.release());
  });
});

describe("links whose text cannot be a name", () => {
  const open = async (body: string) => {
    handlers.note_get = (a) => ({ meta: tree.notes.find((n) => n.id === a.id), body, revision: "1" });
    handlers.note_save = (a) => ((body = a.body as string), { revision: "2", updatedAt: 1 });
    handlers.notes_link_text = () => "What now-";
    const doc = openNoteDoc("a");
    await vi.waitFor(() => expect(doc.status.value).toBe("saved"));
    return doc;
  };
  it("opens the note that an earlier click created", async () => {
    handlers.notes_resolve = (a) => (a.targets as string[]).map((x) => (x === "What now-#Part" ? { item: { type: "note", id: "x" }, path: "X", subpath: "#Part", subpathFound: true } : null));
    await openLink("b", "a", "What now?#Part");
    expect(sent("note_create")).toEqual([]);
    expect(useTabs().activeLeaf?.pane).toMatchObject({ noteId: "x", subpath: "#Part" });
  });
  it("corrects the link when it creates the note", async () => {
    const doc = await open("See [[What now?]] and [[other]]");
    await openNote("a");
    await openLink("b", "a", "What now?");
    expect(sent("note_create")).toMatchObject([{ name: "What now-" }]);
    expect(doc.body.value).toBe("See [[What now-|What now?]] and [[other]]");
    doc.release();
  });
  it("creates nothing when the link cannot be corrected", async () => {
    const doc = await open("no link here");
    await openLink("b", "a", "What now?");
    await openNote("a");
    await openLink("b", "a", "What now?");
    expect(sent("note_create")).toEqual([]);
    expect(useUi().toasts).toHaveLength(2);
    doc.release();
  });
  it("cleans the path only", () => {
    expect(cleanTarget("../a:b/What?.md#Why?")).toBe("../a-b/What-.md#Why?");
    expect(cleanTarget("Folder/Note 1.2")).toBe("Folder/Note 1.2");
  });
  it("rewrites in tables, embeds and Markdown links, and leaves code alone", () => {
    expect(relink("| a |\n|---|\n| [[Q?#H]] |", "Q?#H", "Q-")).toBe("| a |\n|---|\n| [[Q-#H\\|Q? > H]] |");
    expect(relink("![[Q?]] [[Q?|x]] `[[Q?]]`", "Q?", "Q-")).toBe("![[Q-]] [[Q-|x]] `[[Q?]]`");
    expect(relink("[x](Q%3F%20a.md#b)\r\n", "Q? a.md#b", "D (1)/Q- a")).toBe("[x](D%20%281%29/Q-%20a.md#b)\r\n");
    expect(relink("none", "Q?", "Q-")).toBeNull();
  });
});

describe("locking and dates", () => {
  it("forgets the trees on locking, even one that arrives late", async () => {
    const notes = useNotes();
    notes.search("secret");
    let answer: (v: NotesTree) => void = () => undefined;
    handlers.notes_tree = () => new Promise<NotesTree>((done) => (answer = done));
    const late = notes.loadTree("b");
    await vi.waitFor(() => expect(sent("notes_tree")).toHaveLength(2));
    forgetNotes();
    answer(tree);
    await late;
    expect([notes.trees.size, notes.notebooks.length, notes.query, notes.loaded]).toEqual([0, 0, "", false]);
  });
  it("learns the date and the size from a save, and an older tree does not take them back", async () => {
    const notes = useNotes();
    handlers.note_save = () => ({ revision: "2", updatedAt: 50 });
    const doc = openNoteDoc("a");
    await vi.waitFor(() => expect(doc.status.value).toBe("saved"));
    doc.set("não", {});
    await doc.flush();
    expect(notes.noteById.get("a")).toMatchObject({ updatedAt: 50, size: 4 });
    await notes.loadTree("b");
    await notes.changed({ trees: [], notes: [], notebooks: true });
    expect(notes.noteById.get("a")?.updatedAt).toBe(50);
    expect(doc.meta.value?.updatedAt).toBe(50);
    doc.release();
  });
  it("reads only the notes that changed on another device", async () => {
    const notes = useNotes();
    handlers.note_get = (a) => ({ meta: { ...note(a.id as string, "X"), updatedAt: 70, size: 9 }, body: "", revision: "3" });
    await notes.changed({ trees: [], notes: ["x"], notebooks: false });
    expect(notes.noteById.get("x")).toMatchObject({ updatedAt: 70, size: 9, path: "Projects/X" });
    expect(sent("notes_tree")).toHaveLength(1);
  });
});

describe("notebooks", () => {
  it("goes back to the current notebook when it reappears, with or without a notice about the list", async () => {
    const notes = useNotes();
    const other = { ...notebook, id: "o", name: "Other", sort: -1 };
    let books = [other, notebook];
    handlers.notebook_list = () => books;
    handlers.notes_tree = (a) => (a.notebookId === "b" ? tree : { folders: [], notes: [], files: [] });
    await notes.load();
    notes.select("b");
    for (const notebooks of [true, false]) {
      books = [other];
      await notes.changed({ trees: [], notes: [], notebooks: true });
      expect([notes.current?.id, notes.noteById.has("a")]).toEqual(["o", false]);
      books = [other, notebook];
      await notes.changed({ trees: ["b"], notes: ["a"], notebooks });
      expect([notes.current?.id, notes.noteById.has("a")]).toEqual(["b", true]);
    }
  });
});

describe("templates", () => {
  const applied = (body: string, template: string, at: number) => {
    const { head, headEnd, content, from } = templateEdit(body, template, at);
    return head + body.slice(headEnd, from) + content + body.slice(from);
  };
  const template = "---\nstatus: open\n---\n# Title\n";
  it("puts the properties at the start, wherever the cursor is", () => {
    expect(applied("", template, 0)).toBe(template);
    expect(applied("text", template, 0)).toBe(`${template}text`);
    expect(applied("text", template, 4)).toBe("---\nstatus: open\n---\ntext# Title\n");
    expect(applied("---\na: b\n---\nx", template, 5)).toBe("---\na: b\nstatus: open\n---\n# Title\nx");
    expect(applied("---\na: b\n---", "plain", 0)).toBe("---\na: b\n---\nplain");
    expect(applied("\uFEFFtext", template, 0)).toBe(`\uFEFF${template}text`);
  });
});
