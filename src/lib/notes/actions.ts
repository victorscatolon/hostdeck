/** Actions on notes, shared by the side bar, the palette, the panes and the links. They show their own errors. */
import { t } from "@/i18n";
import type { NoteFolder } from "@/ipc/bindings/NoteFolder";
import type { NoteFormat } from "@/ipc/bindings/NoteFormat";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import type { Notebook } from "@/ipc/bindings/Notebook";
import * as ipc from "@/ipc/commands";
import { copyText } from "@/lib/clipboard";
import { leaves, type Leaf, type NoteMode, type PaneSpec, type SplitDir } from "@/lib/layout";
import { closeWindow } from "@/lib/window";
import { useNotes } from "@/stores/notes";
import { useTabs, type NoteAnchor } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";
import { formatMoment } from "./dates";
import { discardNote, flushNote, flushNoteDocs, openNoteDoc, unsavedNotes } from "./doc";
import { templateEdit } from "./template-edit";
import { fillTemplate } from "./templates";

export interface OpenNoteOptions {
  split?: SplitDir;
  /** Always in a new tab. */
  newTab?: boolean;
  mode?: NoteMode;
  /** `#heading` or `#^block`. */
  subpath?: string | null;
  /** Line to show, from 1. */
  line?: number;
}

/** Shows the error instead of rejecting: most callers are clicks. */
const safely =
  <A extends unknown[], R>(run: (...args: A) => Promise<R>) =>
  async (...args: A): Promise<R | undefined> => {
    try {
      return await run(...args);
    } catch (e) {
      useUi().fail(e);
      return undefined;
    }
  };

export const NOTE_NAME_INVALID = /[\\/:*?"<>|#^[\]]/;
/** Name that Obsidian also accepts. */
export const cleanName = (name: string) =>
  name
    .replace(new RegExp(NOTE_NAME_INVALID, "g"), "-")
    // The core refuses a dot or a space at either end.
    .replace(/^[.\s]+|[.\s]+$/g, "");

// Panes

const paneOf = (match: (pane: PaneSpec, leafId: string) => boolean): Leaf | undefined =>
  useTabs()
    .tabs.flatMap((x) => leaves(x.root))
    .find((l) => match(l.pane, l.id));

/** Waits for a pane that was just opened to be able to jump. */
async function revealIn(leafId: string, noteId: string, target: NoteAnchor) {
  const doc = openNoteDoc(noteId);
  try {
    for (let i = 0; i < 100; i++) {
      const reveal = useTabs().hooks.get(leafId)?.reveal;
      if (reveal && doc.status.value !== "loading") {
        // One more frame, for the view to receive the text.
        await new Promise((done) => requestAnimationFrame(done));
        return reveal(target);
      }
      await new Promise((done) => setTimeout(done, 40));
    }
  } finally {
    doc.release();
  }
}

/** Reuses the active pane when it is a note; then a pane that already shows it; then a new tab. */
export const openNote = safely(async (id: string, options: OpenNoteOptions = {}): Promise<string | undefined> => {
  const { split, newTab, mode, subpath = null, line } = options;
  const tabs = useTabs();
  const pane: PaneSpec = { kind: "note", noteId: id, mode, subpath };
  const active = tabs.activeLeaf;
  let leafId: string;
  let shown = false;
  if (split || newTab) leafId = tabs.open(pane, split);
  else {
    const reuse = active?.pane.kind === "note" ? active : paneOf((p) => p.kind === "note" && p.noteId === id);
    if (reuse?.pane.kind === "note") {
      leafId = reuse.id;
      shown = reuse.pane.noteId === id;
      if (!shown && !(await mayCloseNote(reuse.pane.noteId, [leafId]))) return undefined;
      const now = tabs.hooks.get(leafId)?.snapshot?.() ?? reuse.pane;
      if (!shown || mode) tabs.setPane(leafId, { ...pane, mode: mode ?? (now.kind === "note" ? now.mode : undefined) });
      tabs.focusLeaf(leafId, true);
    } else leafId = tabs.open(pane);
  }
  if (line !== undefined) void revealIn(leafId, id, { line });
  else if (subpath && shown) void revealIn(leafId, id, { subpath });
  return leafId;
});

export function openAttachment(fileId: string, options: OpenNoteOptions = {}) {
  const tabs = useTabs();
  const pane: PaneSpec = { kind: "noteFile", fileId };
  if (options.split || options.newTab) return tabs.open(pane, options.split);
  const found = paneOf((p) => p.kind === "noteFile" && p.fileId === fileId);
  if (found) {
    tabs.focusLeaf(found.id, true);
    return found.id;
  }
  if (tabs.activeLeaf?.pane.kind !== "noteFile") return tabs.open(pane);
  tabs.setPane(tabs.activeLeaf.id, pane);
  return tabs.activeLeaf.id;
}

/** Shows an item in the tree of the side bar. */
export function revealInTree(item: NoteItemRef) {
  const notes = useNotes();
  const found = item.type === "note" ? notes.noteById.get(item.id) : item.type === "file" ? notes.fileById.get(item.id) : notes.folderById.get(item.id);
  if (!found) return;
  useUi().showSidebar("notes");
  notes.select(found.notebookId);
  notes.tab = "files";
  notes.revealed = { ...item };
}

export function openItem(item: NoteItemRef, options: OpenNoteOptions = {}) {
  if (item.type === "note") return openNote(item.id, options);
  if (item.type === "file") openAttachment(item.id, options);
  else revealInTree(item);
}

export function openGraph(noteId: string | null = null, split?: SplitDir) {
  const notes = useNotes();
  const notebookId = (noteId && notes.noteById.get(noteId)?.notebookId) || notes.current?.id;
  if (!notebookId) return;
  const found = !split && paneOf((p) => p.kind === "noteGraph" && p.notebookId === notebookId && p.noteId === noteId);
  if (found) useTabs().focusLeaf(found.id, true);
  else useTabs().open({ kind: "noteGraph", notebookId, noteId }, split);
}

/** Saves before the panes `closing` go away. Asks when the text would be lost. */
export async function mayCloseNote(id: string, closing: readonly string[] = []): Promise<boolean> {
  if (await flushNote(id)) return true;
  // Another pane still has the text; with the vault locked it stays in memory.
  if (!useVault().ready || paneOf((p, leafId) => p.kind === "note" && p.noteId === id && !closing.includes(leafId))) return true;
  return askDiscard(unsavedNotes().filter((n) => n.id === id));
}
async function askDiscard(unsaved: { id: string; name: string }[]) {
  if (!unsaved.length) return true;
  const ok = await useUi().confirm({
    title: t("notes.shell.unsaved.title"),
    body: t("notes.shell.unsaved.body"),
    items: unsaved.map((n) => n.name),
    confirmLabel: t("notes.shell.unsaved.discard"),
    danger: true,
  });
  if (ok) for (const n of unsaved) discardNote(n.id);
  return ok;
}
/** Before the app closes. */
export const mayLeaveApp = async () => (!useVault().ready || (await useTabs().mayCloseAll())) && (await mayLeaveNotes());
/** Saves what is pending, and asks when it cannot. Also before an update. */
export async function mayLeaveNotes(): Promise<boolean> {
  if (await flushNoteDocs()) return true;
  if (useVault().ready) return askDiscard(unsavedNotes());
  useUi().toast("error", t("notes.shell.unsaved.title"), t("notes.shell.unsaved.locked"), undefined, { label: t("notes.shell.unsaved.closeAnyway"), run: closeWindow });
  return false;
}

// Creating

/** Current notebook; asks for the name of the first one. */
export async function ensureNotebook(): Promise<Notebook | undefined> {
  return useNotes().current ?? (await newNotebook());
}
export const newNotebook = safely(async (): Promise<Notebook | undefined> => {
  const notes = useNotes();
  const name = await useUi().prompt({ title: t("notes.shell.notebook.new"), label: t("common.name"), confirmLabel: t("common.create") });
  if (!name) return undefined;
  const sort = Math.max(0, ...notes.notebooks.map((n) => n.sort)) + 1;
  // Goes complete: the core only fills the id. The names of the folders follow the language.
  const saved = await notes.saveNotebook({
    id: "",
    name,
    color: null,
    sort,
    dailyFolder: "",
    dailyFormat: "YYYY-MM-DD",
    dailyTemplate: null,
    templatesFolder: t("notes.shell.notebook.templatesDefault"),
    attachmentsFolder: t("notes.shell.notebook.attachmentsDefault"),
    propertyTypes: {},
    bookmarks: [],
  });
  notes.select(saved.id);
  return saved;
});

async function create(notebookId: string, folderId: string | null, name: string, format: NoteFormat = "markdown", body = ""): Promise<NoteMeta> {
  const { meta } = await ipc.noteCreate(notebookId, folderId, name, format, body);
  // `notes:changed` also brings it, but the pane opens right away.
  if (!useNotes().noteById.has(meta.id)) await useNotes().loadTree(notebookId);
  return meta;
}
/** Creates in the folder (or in the root of the current notebook), opens and starts renaming in the tree. */
const creator = (format: NoteFormat, body = "") =>
  safely(async (folderId: string | null = null, options: OpenNoteOptions = {}): Promise<NoteMeta | undefined> => {
    const notes = useNotes();
    const notebook = (folderId && notes.folderById.get(folderId)?.notebookId) || (await ensureNotebook())?.id;
    if (!notebook) return undefined;
    const meta = await create(notebook, folderId, t(`notes.shell.untitled.${format}`), format, body);
    await openNote(meta.id, options);
    if (useUi().sidebarOpen && useUi().sidebarMode === "notes") {
      revealInTree({ type: "note", id: meta.id });
      notes.renaming = `n:${meta.id}`;
    }
    return meta;
  });
export const newNote = creator("markdown");
export const newCanvas = creator("canvas", '{\n\t"nodes": [],\n\t"edges": []\n}');
export const newBase = creator("base", "views:\n  - type: table\n    name: Table\n");

export const newFolder = safely(async (parentId: string | null = null) => {
  const notes = useNotes();
  const notebook = (parentId && notes.folderById.get(parentId)?.notebookId) || (await ensureNotebook())?.id;
  if (!notebook) return;
  const parent = parentId ? `${folderPath(parentId)}/` : "";
  const siblings = new Set((notes.trees.get(notebook)?.folders ?? []).filter((f) => f.parentId === parentId).map((f) => f.name.toLowerCase()));
  const base = t("notes.shell.untitled.folder");
  let name = base;
  for (let i = 1; siblings.has(name.toLowerCase()); i++) name = `${base} ${i}`;
  const folder = await ipc.noteFolderEnsure(notebook, parent + name);
  if (!folder) return;
  if (!notes.folderById.has(folder.id)) await notes.loadTree(notebook);
  revealInTree({ type: "folder", id: folder.id });
  notes.renaming = `f:${folder.id}`;
});

/** Path of a folder from the root. Cycles from concurrent moves end in the root. */
export function folderPath(id: string | null): string {
  const { folderById } = useNotes();
  const names: string[] = [];
  const seen = new Set<string>();
  for (let f = id ? folderById.get(id) : undefined; f && !seen.has(f.id); f = f.parentId ? folderById.get(f.parentId) : undefined) {
    seen.add(f.id);
    names.unshift(f.name);
  }
  return names.join("/");
}

const ATTACHMENT = /\.(png|jpe?g|gif|webp|avif|bmp|svg|pdf|mp3|wav|m4a|ogg|flac|3gp|mp4|webm|ogv|mov|mkv|zip)$/i;

/** Where the note of a missing link goes. `./` and `../` start from the folder of the note with the link. */
export function linkDestination(target: string, fromFolder: string): { folder: string; name: string; format: NoteFormat } | null {
  const path = target.split("#")[0].replace(/\\/g, "/").trim();
  const ext = /\.(md|canvas|base)$/i.exec(path)?.[1].toLowerCase();
  const parts = (ext ? path.slice(0, -ext.length - 1) : path).split("/");
  const out = /^\.\.?\//.test(path) && fromFolder ? fromFolder.split("/") : [];
  for (const p of parts) {
    if (p === "..") out.pop();
    else if (p && p !== ".") out.push(cleanName(p));
  }
  const name = out.pop();
  if (!name) return null;
  return { folder: out.filter(Boolean).join("/"), name, format: ext === "canvas" || ext === "base" ? ext : "markdown" };
}

/** The link with a path made only of names that a note can have. */
export function cleanTarget(target: string): string {
  const at = target.indexOf("#");
  const path = (at < 0 ? target : target.slice(0, at)).trim().replace(/\\/g, "/");
  return path.split("/").map((p) => (/^\.{0,2}$/.test(p) ? p : cleanName(p))).join("/") + (at < 0 ? "" : target.slice(at));
}

/** Creates the note of a link whose text cannot be a name, and corrects the link: otherwise it would never find the note. */
async function createRenamed(fromId: string | null, target: string, run: () => Promise<NoteMeta>): Promise<NoteMeta | undefined> {
  const open = !!fromId && useNotes().noteById.get(fromId)?.format === "markdown" && !!paneOf((p) => p.kind === "note" && p.noteId === fromId);
  const doc = open ? openNoteDoc(fromId) : null;
  try {
    const { relink } = await import("./relink");
    if (!doc || ["loading", "conflict"].includes(doc.status.value) || relink(doc.body.value, target, "x") === null) {
      useUi().toast("error", t("notes.shell.invalidName"), t("notes.shell.invalidNameAction"));
      return undefined;
    }
    const meta = await run();
    const next = relink(doc.body.value, target, await ipc.notesLinkText(fromId, { type: "note", id: meta.id }));
    if (next !== null) doc.set(next, doc);
    return meta;
  } finally {
    doc?.release();
  }
}

/** Follows a link as written in the note `fromId`. A note that does not exist is created. */
export const openLink = safely(async (notebookId: string, fromId: string | null, target: string, options: OpenNoteOptions = {}) => {
  const clean = cleanTarget(target);
  const valid = clean === target.trim();
  const found = (await ipc.notesResolve(notebookId, fromId, valid ? [target] : [target, clean])).find(Boolean);
  if (found) {
    await openItem(found.item, { ...options, subpath: found.subpath });
    return;
  }
  if (ATTACHMENT.test(target.split("#")[0])) return useUi().info(t("notes.shell.fileMissing", { name: target }));
  const from = fromId ? useNotes().noteById.get(fromId) : undefined;
  const to = linkDestination(target, folderPath(from?.folderId ?? null));
  if (!to) return;
  const make = async () => {
    const folder = await ipc.noteFolderEnsure(notebookId, to.folder);
    return create(notebookId, folder?.id ?? null, to.name, to.format);
  };
  const meta = valid ? await make() : await createRenamed(fromId, target, make);
  if (meta) await openNote(meta.id, options);
});

const notesIn = (notebookId: string) => (useNotes().trees.get(notebookId)?.notes ?? []).filter((n) => n.trashedAt === null);
const samePath = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

async function templateBody(notebookId: string, path: string, title: string, date: Date) {
  const template = notesIn(notebookId).find((n) => samePath(n.path, path.replace(/\.md$/i, "")));
  if (!template) {
    useUi().toast("error", t("notes.shell.templateMissing", { path }), t("notes.shell.templateMissingAction"));
    return "";
  }
  await flushNote(template.id);
  return fillTemplate((await ipc.noteGet(template.id)).body, { title, date });
}

/** Opens the daily note, creating it from the template of the notebook. */
export const openDaily = safely(async (date: Date = new Date(), options: OpenNoteOptions = {}) => {
  const notebook = await ensureNotebook();
  if (!notebook) return;
  const parts = [...notebook.dailyFolder.split("/"), ...formatMoment(date, notebook.dailyFormat || "YYYY-MM-DD").split("/")].map(cleanName).filter(Boolean);
  const path = parts.join("/");
  const found = notesIn(notebook.id).find((n) => n.format === "markdown" && samePath(n.path, path));
  if (found) {
    await openNote(found.id, options);
    return;
  }
  const name = parts.pop();
  if (!name) return;
  const body = notebook.dailyTemplate ? await templateBody(notebook.id, notebook.dailyTemplate, name, date) : "";
  const folder = await ipc.noteFolderEnsure(notebook.id, parts.join("/"));
  const meta = await create(notebook.id, folder?.id ?? null, name, "markdown", body);
  await openNote(meta.id, options);
});

export function randomNote() {
  const notebook = useNotes().current;
  const list = notebook ? notesIn(notebook.id).filter((n) => n.format === "markdown") : [];
  if (!list.length) return useUi().info(t("notes.shell.noNotes"));
  return openNote(list[Math.floor(Math.random() * list.length)].id);
}

/** Note named after the minute, as in the Zettelkasten method. */
export const uniqueNote = safely(async () => {
  const notebook = await ensureNotebook();
  if (!notebook) return;
  const meta = await create(notebook.id, null, formatMoment(new Date(), "YYYYMMDDHHmm"));
  await openNote(meta.id);
});

/** Creates a note with a name typed by the user, which may have folders. */
export const createNamed = safely(async (path: string) => {
  const notebook = await ensureNotebook();
  const to = linkDestination(path, "");
  if (!notebook || !to) return;
  const folder = await ipc.noteFolderEnsure(notebook.id, to.folder);
  const meta = await create(notebook.id, folder?.id ?? null, to.name, to.format);
  await openNote(meta.id);
});

/** Note of the active pane. */
export function activeNote(): NoteMeta | undefined {
  const pane = useTabs().activeLeaf?.pane;
  return pane?.kind === "note" ? useNotes().noteById.get(pane.noteId) : undefined;
}

const pick = (title: string, items: { id: string; label: string; detail?: string }[]) =>
  new Promise<string | null>((resolve) => useUi().open("notesPick", { title, items, resolve }));

/** Text at the cursor and properties joined with those of the note. */
export const insertTemplate = safely(async () => {
  const note = activeNote();
  const leafId = useTabs().activeLeaf?.id;
  const notebook = useNotes().notebooks.find((n) => n.id === note?.notebookId);
  if (!note || !notebook || !leafId || note.format !== "markdown") return useUi().info(t("notes.shell.openNoteFirst"));
  const folder = `${notebook.templatesFolder.replace(/^\/|\/$/g, "").toLowerCase()}/`;
  const templates = notesIn(notebook.id).filter((n) => n.format === "markdown" && (folder === "/" || n.path.toLowerCase().startsWith(folder)));
  if (!templates.length) {
    return useUi().toast("info", t("notes.shell.noTemplates"), t("notes.shell.noTemplatesBody", { folder: notebook.templatesFolder }));
  }
  const id = await pick(
    t("notes.shell.insertTemplate"),
    templates.map((n) => ({ id: n.id, label: n.path.slice(folder === "/" ? 0 : folder.length) })),
  );
  const chosen = templates.find((n) => n.id === id);
  if (!chosen) return;
  const text = await templateBody(notebook.id, chosen.path, note.name, new Date());
  const doc = openNoteDoc(note.id);
  try {
    await doc.flush();
    const insert = useTabs().hooks.get(leafId)?.template;
    if (insert) insert(text);
    else {
      const body = doc.body.value;
      const { head, headEnd, content } = templateEdit(body, text, body.length);
      const rest = body.slice(headEnd);
      doc.set(head + rest + (rest && !rest.endsWith("\n") ? "\n" : "") + content, doc);
    }
  } finally {
    doc.release();
  }
});

// Organising

const refsKey = (i: NoteItemRef) => `${i.type}:${i.id}`;
/** The folders of the list and those inside them, however deep. */
function subfolders(items: NoteItemRef[]): NoteFolder[] {
  const { folderById } = useNotes();
  const chosen = new Set(items.flatMap((i) => (i.type === "folder" ? [i.id] : [])));
  if (!chosen.size) return [];
  return [...folderById.values()].filter((folder) => {
    const seen = new Set<string>();
    for (let f: NoteFolder | undefined = folder; f && !seen.has(f.id); f = f.parentId ? folderById.get(f.parentId) : undefined) {
      if (chosen.has(f.id)) return true;
      seen.add(f.id);
    }
    return false;
  });
}
/** Notes and attachments inside the folders of the list, plus the items themselves. */
function contents(items: NoteItemRef[]) {
  const notes = useNotes();
  const folders = new Set(subfolders(items).map((f) => f.id));
  const chosen = new Set(items.map(refsKey));
  const of = <T extends { id: string; folderId: string | null; trashedAt: number | null }>(list: Iterable<T>, type: "note" | "file") =>
    [...list].filter((x) => x.trashedAt === null && (chosen.has(`${type}:${x.id}`) || (x.folderId !== null && folders.has(x.folderId)))).map((x) => ({ ref: { type, id: x.id }, folderId: x.folderId }));
  return [...of(notes.noteById.values(), "note"), ...of(notes.fileById.values(), "file")];
}

export const trashItems = safely(async (items: NoteItemRef[]) => {
  if (!items.length) return;
  const notes = useNotes();
  const ui = useUi();
  const first = items[0].type === "folder" ? notes.folderById.get(items[0].id) : items[0].type === "note" ? notes.noteById.get(items[0].id) : notes.fileById.get(items[0].id);
  if (!first) return;
  // The folders are deleted, so undoing has to create them again: remember the paths, parents first.
  const moved = contents(items);
  const folders = subfolders(items).map((f) => ({ id: f.id, path: folderPath(f.id) })).sort((a, b) => a.path.split("/").length - b.path.split("/").length);
  await flushNoteDocs();
  await ipc.notesTrash(items);
  const gone = new Set(moved.map((x) => x.ref.id));
  useTabs().closeWhere((p) => (p.kind === "note" && gone.has(p.noteId)) || (p.kind === "noteFile" && gone.has(p.fileId)));
  ui.toast("info", items.length === 1 ? t("notes.shell.trashed", { name: first.name }) : t("notes.shell.trashedMany", { n: items.length }), undefined, undefined, {
    label: t("notes.shell.undo"),
    run: async () => {
      const again = new Map<string, string | null>();
      for (const f of folders) again.set(f.id, (await ipc.noteFolderEnsure(first.notebookId, f.path))?.id ?? null);
      // `null`, for what was in a folder that still exists, is that folder.
      const groups = new Map<string | null, NoteItemRef[]>();
      for (const x of moved) {
        const to = (x.folderId && again.get(x.folderId)) || null;
        groups.set(to, [...(groups.get(to) ?? []), x.ref]);
      }
      for (const [to, refs] of groups) await ipc.notesRestore(refs, to);
    },
  });
});

export const restoreItems = safely(async (items: NoteItemRef[]) => {
  await ipc.notesRestore(items);
  useUi().ok(t("notes.shell.restored", { n: items.length }, items.length));
});
export const purgeItems = safely(async (items: NoteItemRef[], name?: string) => {
  if (!items.length) return;
  const ok = await useUi().confirm({
    title: name ? t("notes.shell.purgeTitle", { name }) : t("notes.shell.emptyTrashTitle", { n: items.length }, items.length),
    body: t("common.cannotUndo"),
    confirmLabel: t("common.delete"),
    danger: true,
  });
  if (ok) await ipc.notesPurge(items);
});

/** Asks whether to update the links, when a note has any. `false` if the name was not changed. */
export const renameItem = safely(async (item: NoteItemRef, name: string): Promise<boolean> => {
  const ui = useUi();
  const next = name.trim();
  if (!next) return false;
  if (NOTE_NAME_INVALID.test(next) || next.startsWith(".")) {
    ui.toast("error", t("notes.shell.invalidName"), t("notes.shell.invalidNameAction"));
    return false;
  }
  // What was typed in the notes that link here would conflict with the rewritten links.
  await flushNoteDocs();
  let update = true;
  if (item.type === "note") {
    const { backlinks } = await ipc.noteLinks(item.id);
    if (backlinks.length) {
      const answer = await new Promise<boolean | null>((resolve) => ui.open("noteLinksUpdate", { count: backlinks.length, resolve }));
      if (answer === null) return false;
      update = answer;
    }
  }
  const changed = await ipc.notesRename(item, next, update);
  if (changed) ui.ok(t("notes.shell.linksUpdated", { n: changed }, changed));
  return true;
});

/** Without what is already inside another chosen folder. */
export function topItems(items: NoteItemRef[]): NoteItemRef[] {
  const notes = useNotes();
  const folders = new Set(items.flatMap((i) => (i.type === "folder" ? [i.id] : [])));
  const parentOf = (i: NoteItemRef) =>
    (i.type === "folder" ? notes.folderById.get(i.id)?.parentId : i.type === "note" ? notes.noteById.get(i.id)?.folderId : notes.fileById.get(i.id)?.folderId) ?? null;
  return items.filter((i) => {
    const seen = new Set<string>();
    for (let f = parentOf(i); f && !seen.has(f); f = notes.folderById.get(f)?.parentId ?? null) {
      if (folders.has(f)) return false;
      seen.add(f);
    }
    return true;
  });
}
/** A folder does not go into itself. */
export function canMove(items: NoteItemRef[], folderId: string | null): boolean {
  const { folderById } = useNotes();
  const seen = new Set<string>();
  for (let f = folderId; f && !seen.has(f); f = folderById.get(f)?.parentId ?? null) {
    if (items.some((i) => i.type === "folder" && i.id === f)) return false;
    seen.add(f);
  }
  return true;
}
export const moveItems = safely(async (items: NoteItemRef[], folderId: string | null) => {
  const top = topItems(items);
  if (!top.length || !canMove(top, folderId)) return;
  await flushNoteDocs();
  const changed = await ipc.notesMove(top, folderId);
  if (changed) useUi().ok(t("notes.shell.linksUpdated", { n: changed }, changed));
});
const ROOT = "/";
export async function askMove(items: NoteItemRef[]) {
  const notes = useNotes();
  const top = topItems(items);
  const first = top[0];
  if (!first) return;
  const notebookId = (first.type === "folder" ? notes.folderById : first.type === "note" ? notes.noteById : notes.fileById).get(first.id)?.notebookId;
  const folders = (notebookId && notes.trees.get(notebookId)?.folders) || [];
  const options = folders.filter((f) => canMove(top, f.id)).map((f) => ({ id: f.id, label: folderPath(f.id) }));
  options.sort((a, b) => a.label.localeCompare(b.label, undefined, { numeric: true }));
  const to = await pick(t("notes.shell.moveTo"), [{ id: ROOT, label: t("notes.shell.root") }, ...options]);
  if (to) await moveItems(top, to === ROOT ? null : to);
}

export const duplicateItem = safely(async (item: NoteItemRef) => {
  const notes = useNotes();
  if (item.type === "note") {
    await flushNote(item.id);
    const { meta, body } = await ipc.noteGet(item.id);
    const copy = await create(meta.notebookId, meta.folderId, t("common.copyOf", { name: meta.name }), meta.format, body);
    await openNote(copy.id);
  } else if (item.type === "file") {
    const file = notes.fileById.get(item.id);
    if (!file) return;
    const dot = file.name.lastIndexOf(".");
    const stem = dot > 0 ? file.name.slice(0, dot) : file.name;
    await ipc.noteFileAdd(file.notebookId, file.folderId, t("common.copyOf", { name: stem }) + file.name.slice(stem.length), new Uint8Array(await ipc.noteFileRead(item.id)));
  }
});

export const copyLink = safely(async (item: NoteItemRef) => {
  await copyText(`[[${await ipc.notesLinkText(null, item)}]]`);
  useUi().ok(t("notes.shell.linkCopied"));
});

/** Adds or removes the bookmark of an item. */
export const toggleBookmark = safely(async (item: NoteItemRef) => {
  if (item.type === "file") return;
  const notes = useNotes();
  const owner = (item.type === "note" ? notes.noteById : notes.folderById).get(item.id)?.notebookId;
  const notebook = notes.notebooks.find((n) => n.id === owner);
  if (!notebook) return;
  const rest = notebook.bookmarks.filter((b) => !(b.type === item.type && b.id === item.id));
  const { type, id } = item;
  const added = type === "note" ? { type, id, subpath: null, title: null } : { type, id };
  await notes.saveNotebook({ ...notebook, bookmarks: rest.length < notebook.bookmarks.length ? rest : [...rest, added] });
});
export const isBookmarked = (item: NoteItemRef) => useNotes().notebooks.some((n) => n.bookmarks.some((b) => b.type === item.type && b.id === item.id));

export const deleteNotebook = safely(async (notebook: Notebook) => {
  const notes = useNotes();
  const tree = notes.trees.get(notebook.id);
  const ok = await useUi().confirm({
    title: t("notes.shell.notebook.deleteTitle", { name: notebook.name }),
    body: t("notes.shell.notebook.deleteBody", { notes: tree?.notes.length ?? 0, files: tree?.files.length ?? 0 }),
    confirmLabel: t("common.delete"),
    danger: true,
    typed: notebook.name,
  });
  if (!ok) return;
  await flushNoteDocs();
  const own = new Set([...(tree?.notes ?? []), ...(tree?.files ?? [])].map((x) => x.id));
  await ipc.notebookDelete(notebook.id);
  useTabs().closeWhere(
    (p) => (p.kind === "note" && own.has(p.noteId)) || (p.kind === "noteFile" && own.has(p.fileId)) || (p.kind === "noteGraph" && p.notebookId === notebook.id),
  );
  await notes.load();
});

/** New note with a link to the host or database, which is how the two are connected. */
export const newNoteAbout = safely(async (kind: "host" | "database", entity: { id: string; name: string }) => {
  const notebook = await ensureNotebook();
  if (!notebook) return;
  const label = entity.name.replace(/[\\[\]]/g, "\\$&");
  const meta = await create(notebook.id, null, cleanName(entity.name) || t("notes.shell.untitled.markdown"), "markdown", `[${label}](hostdeck://${kind}/${entity.id})\n\n`);
  await openNote(meta.id, { newTab: true });
});

/** Shows the search of the side bar, with a query if given. */
export function searchNotes(query?: string) {
  const notes = useNotes();
  useUi().showSidebar("notes");
  if (query !== undefined) notes.search(query);
  else notes.tab = "search";
  notes.focusSearch++;
}
