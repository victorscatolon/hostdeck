import { defineStore } from "pinia";
import { computed, ref, shallowRef } from "vue";
import type { Notebook } from "@/ipc/bindings/Notebook";
import type { NoteFile } from "@/ipc/bindings/NoteFile";
import type { NoteFolder } from "@/ipc/bindings/NoteFolder";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import type { NotesChanged } from "@/ipc/bindings/NotesChanged";
import type { NotesTree } from "@/ipc/bindings/NotesTree";
import { noteGet, notebookList, notebookSave, notesTree } from "@/ipc/commands";
import { noteDocsChanged, noteMetaChanged, onNoteStamp, type NoteStamp } from "@/lib/notes/doc";
import { onNotesLock } from "@/lib/notes/lock";

const CURRENT = "notes.notebook";
/** From here on, reading the whole tree costs less than reading the notes one by one. */
const MANY = 20;

/** Notebooks and their trees. The texts are in `lib/notes/doc.ts`. */
export const useNotes = defineStore("notes", () => {
  const notebooks = shallowRef<Notebook[]>([]);
  const trees = shallowRef<ReadonlyMap<string, NotesTree>>(new Map());
  const currentId = ref(localStorage.getItem(CURRENT) ?? "");
  const loaded = ref(false);
  /** Increases with every `notes:changed`: watch it to refresh what depends on the index. */
  const changes = ref(0);

  const current = computed(() => notebooks.value.find((n) => n.id === currentId.value) ?? notebooks.value[0]);
  const all = computed(() => [...trees.value.values()]);
  const noteById = computed(() => new Map<string, NoteMeta>(all.value.flatMap((t) => t.notes.map((n) => [n.id, n] as const))));
  const folderById = computed(() => new Map<string, NoteFolder>(all.value.flatMap((t) => t.folders.map((f) => [f.id, f] as const))));
  const fileById = computed(() => new Map<string, NoteFile>(all.value.flatMap((t) => t.files.map((f) => [f.id, f] as const))));

  /** Changes on locking: what was asked before does not come back into the memory. */
  let session = 0;
  async function loadTree(id: string) {
    const mine = session;
    const tree = await notesTree(id);
    if (mine !== session) return;
    const known = noteById.value;
    // A save that ended while the tree was on the way is newer than it.
    const fresh = tree.notes.map((n) => {
      const old = known.get(n.id);
      return old && old.updatedAt > n.updatedAt ? { ...n, updatedAt: old.updatedAt, size: old.size } : n;
    });
    trees.value = new Map(trees.value).set(id, { ...tree, notes: fresh });
  }
  /** New dates and sizes, without reading the trees again. */
  function stamp(list: NoteStamp[]) {
    const byBook = new Map<string, Map<string, NoteStamp>>();
    for (const s of list) {
      const now = noteById.value.get(s.id);
      if (!now || s.updatedAt < now.updatedAt || (s.updatedAt === now.updatedAt && s.size === now.size)) continue;
      byBook.set(now.notebookId, (byBook.get(now.notebookId) ?? new Map<string, NoteStamp>()).set(s.id, s));
    }
    if (!byBook.size) return;
    const next = new Map(trees.value);
    for (const [book, stamps] of byBook) {
      const tree = next.get(book);
      if (tree) next.set(book, { ...tree, notes: tree.notes.map((n) => { const s = stamps.get(n.id); return s ? { ...n, updatedAt: s.updatedAt, size: s.size } : n; }) });
    }
    trees.value = next;
  }
  onNoteStamp((s) => stamp([s]));
  async function load() {
    const mine = session;
    const list = await notebookList();
    if (mine !== session) return;
    notebooks.value = list;
    const known = new Set(notebooks.value.map((n) => n.id));
    trees.value = new Map([...trees.value].filter(([id]) => known.has(id)));
    await Promise.all(notebooks.value.map((n) => loadTree(n.id)));
    if (mine === session) loaded.value = true;
  }
  /** On locking: names, tags and what was searched are as private as the texts. */
  function clear() {
    session++;
    notebooks.value = [];
    trees.value = new Map();
    loaded.value = false;
    query.value = "";
    renaming.value = null;
    revealed.value = null;
    focusSearch.value = 0;
  }
  onNotesLock(clear);
  function select(id: string) {
    currentId.value = id;
    localStorage.setItem(CURRENT, id);
  }
  /** Handler of `notes:changed`. */
  async function changed(e: NotesChanged) {
    const everything = !e.notebooks && !e.trees.length && !e.notes.length;
    const closed = noteDocsChanged(everything ? null : e.notes);
    // An edit made here brings back a notebook deleted on another device, along with its tree.
    const returned = e.trees.some((id) => !notebooks.value.some((n) => n.id === id));
    if (e.notebooks || everything || returned) await load();
    else {
      const stale = closed.flatMap((id) => noteById.value.get(id) ?? []).filter((n) => !e.trees.includes(n.notebookId));
      if (stale.length > MANY) await Promise.all([...new Set([...e.trees, ...stale.map((n) => n.notebookId)])].map(loadTree));
      else {
        const [, read] = await Promise.all([Promise.all(e.trees.map(loadTree)), Promise.allSettled(stale.map((n) => noteGet(n.id)))]);
        // One that was deleted meanwhile has its own event.
        stamp(read.flatMap((r) => (r.status === "fulfilled" ? [r.value.meta] : [])));
      }
    }
    noteMetaChanged((id) => noteById.value.get(id));
    changes.value++;
  }
  async function saveNotebook(value: Notebook) {
    const saved = await notebookSave(value);
    const known = notebooks.value.some((n) => n.id === saved.id);
    notebooks.value = known ? notebooks.value.map((n) => (n.id === saved.id ? saved : n)) : [...notebooks.value, saved];
    if (!known) await loadTree(saved.id);
    return saved;
  }

  /** Row of the tree being renamed, as `n:id`, `f:id` or `a:id`. */
  const renaming = ref<string | null>(null);
  const tab = ref<"files" | "search" | "tags" | "bookmarks" | "trash">("files");
  const query = ref("");
  /** Item the tree must expand to and scroll to. */
  const revealed = shallowRef<NoteItemRef | null>(null);
  /** Increases to ask for the focus in the search field. */
  const focusSearch = ref(0);
  /** Shows the results of a query in the side bar. */
  function search(text: string) {
    query.value = text;
    tab.value = "search";
  }

  return { notebooks, trees, currentId, current, loaded, changes, noteById, folderById, fileById, load, loadTree, select, changed, saveNotebook, renaming, tab, query, search, revealed, focusSearch };
});
