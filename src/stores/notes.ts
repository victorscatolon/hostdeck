import { defineStore } from "pinia";
import { computed, ref, shallowRef } from "vue";
import type { Notebook } from "@/ipc/bindings/Notebook";
import type { NoteFile } from "@/ipc/bindings/NoteFile";
import type { NoteFolder } from "@/ipc/bindings/NoteFolder";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import type { NotesChanged } from "@/ipc/bindings/NotesChanged";
import type { NotesTree } from "@/ipc/bindings/NotesTree";
import { notebookList, notebookSave, notesTree } from "@/ipc/commands";
import { noteDocsChanged, noteMetaChanged } from "@/lib/notes/doc";

const CURRENT = "notes.notebook";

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

  async function loadTree(id: string) {
    const tree = await notesTree(id);
    trees.value = new Map(trees.value).set(id, tree);
  }
  async function load() {
    notebooks.value = await notebookList();
    const known = new Set(notebooks.value.map((n) => n.id));
    trees.value = new Map([...trees.value].filter(([id]) => known.has(id)));
    await Promise.all(notebooks.value.map((n) => loadTree(n.id)));
    loaded.value = true;
  }
  function select(id: string) {
    currentId.value = id;
    localStorage.setItem(CURRENT, id);
  }
  /** Handler of `notes:changed`. */
  async function changed(e: NotesChanged) {
    const everything = !e.notebooks && !e.trees.length && !e.notes.length;
    noteDocsChanged(everything ? null : e.notes);
    if (e.notebooks || everything) await load();
    else await Promise.all(e.trees.map(loadTree));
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
