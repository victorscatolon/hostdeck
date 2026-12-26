<script setup lang="ts">
import {
  ArrowDownUp, Bookmark, BookmarkMinus, CalendarDays, ChevronRight, ChevronsDownUp, Columns2, Copy, Dices, Ellipsis, FileText, Fingerprint, Folder, FolderInput, FolderOpen, FolderPlus,
  Link2, LocateFixed, Paperclip, Pencil, Shapes, SquareArrowOutUpRight, SquarePen, Table2, Trash2, Waypoints,
} from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import type { Notebook } from "@/ipc/bindings/Notebook";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import {
  activeNote, askMove, copyLink, duplicateItem, isBookmarked, newBase, newCanvas, newFolder, newNote, openDaily, openGraph, openItem, randomNote, renameItem, toggleBookmark, topItems, trashItems, uniqueNote,
} from "@/lib/notes/actions";
import { displayCombo, isMac } from "@/lib/combo";
import { vTip } from "@/lib/tooltip";
import { useKeymap } from "@/stores/keymap";
import { useNotes } from "@/stores/notes";
import { useTabs } from "@/stores/tabs";
import { startTreeDrag, treeDrag } from "./drag";
import { buildFolders, keyOf, ORDERS, refOf, treeRows, type TreeOrder, type TreeRow } from "./tree";
import { rowHeight } from "@/lib/platform";
import { useVirtualRows } from "./virtual";

const props = defineProps<{ notebook: Notebook }>();
const notes = useNotes();
const tabs = useTabs();
const keymap = useKeymap();
const { t } = useI18n();

const HEIGHT = rowHeight(26);
const ORDER = "notes.order";
const FOLLOW = "notes.follow";
const openKey = () => `notes.open.${props.notebook.id}`;
const readOpen = (): Set<string> => {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(openKey()) ?? "[]");
    return new Set(Array.isArray(v) ? v.map(String) : []);
  } catch {
    return new Set();
  }
};
const saved = localStorage.getItem(ORDER) as TreeOrder | null;
const order = ref<TreeOrder>(saved && ORDERS.includes(saved) ? saved : "nameAsc");
const follow = ref(localStorage.getItem(FOLLOW) !== "0");
const open = ref(readOpen());
const tree = computed(() => notes.trees.get(props.notebook.id));
const root = computed(() => tree.value && buildFolders(tree.value, order.value));
const rows = computed(() => (root.value ? treeRows(root.value, open.value) : []));
const indexOf = computed(() => new Map(rows.value.map((r, i) => [r.key, i])));

const box = ref<HTMLElement | null>(null);
const { start, end, total, onScroll, show } = useVirtualRows(box, () => rows.value.length, HEIGHT);
const visible = computed(() => rows.value.slice(start.value, end.value));

function setOpen(next: Set<string>) {
  open.value = next;
  localStorage.setItem(openKey(), JSON.stringify([...next]));
}
function toggle(id: string, on = !open.value.has(id)) {
  const next = new Set(open.value);
  if (on) next.add(id);
  else next.delete(id);
  setOpen(next);
}
function setOrder(o: TreeOrder) {
  order.value = o;
  localStorage.setItem(ORDER, o);
}
function setFollow(on: boolean) {
  follow.value = on;
  localStorage.setItem(FOLLOW, on ? "1" : "0");
  if (on) revealActive();
}

// Focus and selection. The tree keeps the DOM focus: the row under it may not be drawn.
const focused = ref("");
const selection = ref<ReadonlySet<string>>(new Set());
let anchor = "";
const current = computed(() => (indexOf.value.has(focused.value) ? focused.value : (rows.value[0]?.key ?? "")));
// When the row goes away (moved, in the trash), the focus stays at the same height.
watch(rows, (now, before) => {
  if (!focused.value || indexOf.value.has(focused.value)) return;
  const at = before.findIndex((r) => r.key === focused.value);
  focused.value = anchor = now.at(Math.min(at, now.length - 1))?.key ?? "";
  selection.value = new Set();
});
const activeKey = computed(() => {
  const pane = tabs.activeLeaf?.pane;
  return pane?.kind === "note" ? `n:${pane.noteId}` : pane?.kind === "noteFile" ? `a:${pane.fileId}` : "";
});
const rowAt = (key: string): TreeRow | undefined => rows.value[indexOf.value.get(key) ?? -1];
function choose(key: string, extend = false) {
  focused.value = key;
  if (!extend) {
    anchor = key;
    selection.value = new Set([key]);
  } else {
    const [a, b] = [indexOf.value.get(anchor) ?? 0, indexOf.value.get(key) ?? 0].sort((x, y) => x - y);
    selection.value = new Set(rows.value.slice(a, b + 1).map((r) => r.key));
  }
  show(indexOf.value.get(key) ?? -1);
}
function toggleChoice(key: string) {
  const next = new Set(selection.value);
  if (!next.delete(key)) next.add(key);
  selection.value = next;
  focused.value = anchor = key;
}
/** The selection when the row is part of it; otherwise only the row. */
const targets = (key: string): NoteItemRef[] => (selection.value.has(key) ? rows.value.filter((r) => selection.value.has(r.key)).map((r) => refOf(r.key)) : [refOf(key)]);

async function reveal(item: NoteItemRef) {
  const found = item.type === "note" ? notes.noteById.get(item.id) : item.type === "file" ? notes.fileById.get(item.id) : undefined;
  const next = new Set(open.value);
  const seen = new Set<string>();
  for (let f = item.type === "folder" ? notes.folderById.get(item.id)?.parentId : found?.folderId; f && !seen.has(f); f = notes.folderById.get(f)?.parentId) {
    seen.add(f);
    next.add(f);
  }
  if (next.size !== open.value.size) setOpen(next);
  await nextTick();
  const key = keyOf(item);
  if (!indexOf.value.has(key)) return;
  focused.value = anchor = key;
  selection.value = new Set([key]);
  show(indexOf.value.get(key) ?? -1, true);
}
function revealActive() {
  const key = activeKey.value;
  if (!key) return;
  const item = refOf(key);
  const owner = (item.type === "note" ? notes.noteById : notes.fileById).get(item.id)?.notebookId;
  if (owner === props.notebook.id) void reveal(item);
}
watch(activeKey, () => follow.value && revealActive());
watch(
  () => notes.revealed,
  (item) => {
    if (!item) return;
    notes.revealed = null;
    void reveal(item);
  },
  { flush: "post", immediate: true },
);
onMounted(() => follow.value && !notes.revealed && revealActive());

// Renaming
const draft = ref("");
const input = ref<HTMLInputElement[]>([]);
let renamingSince = 0;
const STEM = /\.[^.]+$/;
watch(
  () => notes.renaming,
  async (key) => {
    const row = key ? rowAt(key) : undefined;
    if (!key) return;
    renamingSince = performance.now();
    draft.value = row?.name ?? "";
    await nextTick();
    show(indexOf.value.get(key) ?? -1);
    await nextTick();
    const el = input.value[0] as HTMLInputElement | undefined;
    if (!el) return;
    draft.value = rowAt(key)?.name ?? "";
    await nextTick();
    el.focus();
    el.setSelectionRange(0, key.startsWith("a:") ? draft.value.replace(STEM, "").length : draft.value.length);
  },
  { flush: "post", immediate: true },
);
let clicked = false;
/** The pane of a new note takes the focus when it finishes loading; the name comes first. */
function onBlur(e: FocusEvent) {
  const el = e.target as HTMLInputElement;
  if (!clicked && performance.now() - renamingSince < 1500) setTimeout(() => el.isConnected && el.focus(), 0);
  else void endRename(true, false);
}
const onPress = () => {
  clicked = true;
  setTimeout(() => (clicked = false), 0);
};
onMounted(() => addEventListener("pointerdown", onPress, { capture: true }));
onBeforeUnmount(() => removeEventListener("pointerdown", onPress, { capture: true }));
async function endRename(commit: boolean, refocus = true) {
  const key = notes.renaming;
  if (!key) return;
  const row = rowAt(key);
  notes.renaming = null;
  if (refocus) {
    // A note that was just created goes on to the writing; the others go back to the tree.
    const leaf = tabs.activeLeaf;
    if (commit && key === activeKey.value && leaf) tabs.focusLeaf(leaf.id, true);
    else box.value?.focus();
  }
  if (commit && row && draft.value.trim() !== row.name) await renameItem(refOf(key), draft.value);
}

function activate(row: TreeRow, how: "here" | "tab" | "beside" = "here") {
  if (row.type === "folder") return toggle(row.folder.id);
  void openItem(refOf(row.key), how === "tab" ? { newTab: true } : how === "beside" ? { split: "row" } : {});
}
function onClick(e: MouseEvent, row: TreeRow) {
  box.value?.focus({ preventScroll: true });
  if (e.shiftKey) return choose(row.key, true);
  if (isMac ? e.metaKey : e.ctrlKey) return toggleChoice(row.key);
  choose(row.key);
  activate(row);
}
function onKey(e: KeyboardEvent) {
  if (e.target !== e.currentTarget || e.altKey) return;
  const list = rows.value;
  const at = indexOf.value.get(current.value) ?? 0;
  const row = list.at(at);
  if (!row) return;
  const mod = isMac ? e.metaKey : e.ctrlKey;
  const go = (i: number) => {
    const next = list[Math.max(0, Math.min(list.length - 1, i))];
    choose(next.key, e.shiftKey);
  };
  const page = Math.max(1, Math.floor((box.value?.clientHeight ?? 300) / HEIGHT) - 1);
  const actions: Record<string, () => void> = {
    ArrowDown: () => go(at + 1),
    ArrowUp: () => go(at - 1),
    PageDown: () => go(at + page),
    PageUp: () => go(at - page),
    Home: () => go(0),
    End: () => go(list.length - 1),
    ArrowRight: () => {
      if (row.type !== "folder") return;
      if (!row.open) toggle(row.folder.id, true);
      else if (!row.empty) go(at + 1);
    },
    ArrowLeft: () => {
      if (row.type === "folder" && row.open) toggle(row.folder.id, false);
      else if (row.parent) choose(row.parent);
    },
    Enter: () => activate(row, mod ? "beside" : "here"),
    " ": () => toggleChoice(row.key),
    F2: () => (notes.renaming = row.key),
    Delete: () => void trashItems(topItems(targets(row.key))),
    Escape: () => (selection.value = new Set([row.key])),
  };
  if (mod && e.key.toLowerCase() === "a") selection.value = new Set(list.map((r) => r.key));
  else if (mod && e.key !== "Enter") return;
  else if (e.key in actions) actions[e.key]();
  else return;
  e.preventDefault();
}

// Context menu: a single one for the whole tree, filled for the row that asked for it.
const menuKey = ref("");
function onContext(e: MouseEvent) {
  const row = (e.target as HTMLElement).closest<HTMLElement>("[data-key]")?.dataset.key;
  // From the keyboard the event comes from the tree itself.
  menuKey.value = row ?? (e.target === box.value && e.button !== 2 ? current.value : "");
  if (menuKey.value && !selection.value.has(menuKey.value)) choose(menuKey.value);
}
const createItems = (folderId: string | null): MenuItem[] => [
  { label: t("notes.shell.tree.newNote"), icon: SquarePen, run: () => void newNote(folderId) },
  { label: t("notes.shell.tree.newFolder"), icon: FolderPlus, run: () => void newFolder(folderId) },
  { label: t("notes.shell.tree.newCanvas"), icon: Shapes, run: () => void newCanvas(folderId) },
  { label: t("notes.shell.tree.newBase"), icon: Table2, run: () => void newBase(folderId) },
];
const menu = computed<MenuItem[]>(() => {
  const row = rowAt(menuKey.value);
  if (!row) return createItems(null);
  const items = targets(row.key);
  const many = items.length > 1;
  const item = refOf(row.key);
  const trash = { label: many ? t("notes.shell.tree.trashMany", { n: items.length }) : t("notes.shell.tree.trash"), icon: Trash2, danger: true, run: () => void trashItems(topItems(items)) };
  const move = { label: t("notes.shell.tree.move"), icon: FolderInput, run: () => void askMove(items) };
  if (many) return [move, { separator: true }, trash];
  const bookmarked = isBookmarked(item);
  const bookmark = {
    label: t(bookmarked ? "notes.shell.tree.unbookmark" : "notes.shell.tree.bookmark"),
    icon: bookmarked ? BookmarkMinus : Bookmark,
    run: () => void toggleBookmark(item),
  };
  // The menu gives the focus back to the tree when it closes; the field needs it after that.
  const rename = { label: t("notes.shell.tree.rename"), icon: Pencil, shortcut: "F2", run: () => setTimeout(() => (notes.renaming = row.key), 60) };
  if (row.type === "folder") return [...createItems(row.folder.id), { separator: true }, rename, move, bookmark, { separator: true }, trash];
  return [
    { label: t("notes.shell.tree.open"), icon: FileText, run: () => activate(row) },
    { label: t("notes.shell.tree.openTab"), icon: SquareArrowOutUpRight, run: () => activate(row, "tab") },
    { label: t("notes.shell.tree.openBeside"), icon: Columns2, run: () => activate(row, "beside") },
    ...(row.type === "note" ? [{ label: t("notes.shell.tree.localGraph"), icon: Waypoints, run: () => openGraph(row.note.id) }] : []),
    { separator: true },
    ...createItems(row.type === "note" ? row.note.folderId : row.file.folderId).slice(0, 2),
    { separator: true },
    rename,
    move,
    { label: t("notes.shell.tree.duplicate"), icon: Copy, run: () => void duplicateItem(item) },
    ...(row.type === "note" ? [bookmark] : []),
    { label: t("notes.shell.tree.copyLink"), icon: Link2, run: () => void copyLink(item) },
    { separator: true },
    trash,
  ];
});
const moreItems = computed<MenuItem[]>(() => [
  ...createItems(null).slice(2),
  { separator: true },
  { label: t("notes.shell.tree.daily"), icon: CalendarDays, shortcut: displayCombo(keymap.combos.dailyNote), run: () => void openDaily() },
  { label: t("notes.shell.tree.unique"), icon: Fingerprint, run: () => void uniqueNote() },
  { label: t("notes.shell.tree.random"), icon: Dices, run: () => void randomNote() },
  { label: t("notes.shell.graph"), icon: Waypoints, shortcut: displayCombo(keymap.combos.noteGraph), run: () => openGraph() },
  { separator: true },
  { label: t("notes.shell.tree.reveal"), icon: LocateFixed, disabled: !activeNote(), run: revealActive },
  { label: t("notes.shell.tree.follow"), checked: follow.value, run: () => setFollow(!follow.value) },
]);
const orderItems = computed<MenuItem[]>(() => ORDERS.map((o) => ({ label: t(`notes.shell.tree.order.${o}`), checked: order.value === o, run: () => setOrder(o) })));

function onPointerDown(e: PointerEvent, row: TreeRow) {
  if (!box.value || (e.target as HTMLElement).closest("input")) return;
  startTreeDrag(
    e,
    box.value,
    () => {
      const refs = topItems(targets(row.key));
      return { refs, label: refs.length === 1 ? row.name : t("notes.shell.tree.items", { n: refs.length }) };
    },
    (id) => toggle(id, true),
  );
}
const folderOf = (row: TreeRow) => (row.type === "folder" ? row.folder.id : row.parent ? row.parent.slice(2) : "");
const icon = (row: TreeRow) =>
  row.type === "folder" ? (row.open ? FolderOpen : Folder) : row.type === "file" ? Paperclip : row.note.format === "canvas" ? Shapes : row.note.format === "base" ? Table2 : FileText;
</script>
<template>
  <div class="flex min-h-0 flex-1 flex-col">
    <div class="flex items-center gap-0.5 px-2 pb-1">
      <IconButton :icon="SquarePen" :label="t('notes.shell.tree.newNote')" :combo="displayCombo(keymap.combos.newNote)" @click="newNote()" />
      <IconButton :icon="FolderPlus" :label="t('notes.shell.tree.newFolder')" @click="newFolder()" />
      <span class="flex-1" />
      <UiMenu :items="orderItems" align="end"><IconButton :icon="ArrowDownUp" :label="t('notes.shell.tree.sort')" /></UiMenu>
      <IconButton :icon="ChevronsDownUp" :label="t('notes.shell.tree.collapse')" @click="setOpen(new Set())" />
      <UiMenu :items="moreItems" align="end"><IconButton :icon="Ellipsis" :label="t('notes.shell.tree.more')" /></UiMenu>
    </div>
    <UiContextMenu :items="menu">
      <div
        ref="box"
        role="tree"
        tabindex="0"
        aria-multiselectable="true"
        :aria-label="t('notes.shell.tree.label')"
        :aria-activedescendant="current ? `note-row-${current}` : undefined"
        class="group/tree min-h-0 flex-1 overflow-y-auto px-1.5 pb-6 outline-none"
        :class="treeDrag.over === '' && 'bg-accent-soft'"
        @scroll.passive="onScroll"
        @keydown="onKey"
        @contextmenu.capture="onContext"
      >
        <div class="relative" :style="{ height: `${total}px` }">
          <div
            v-for="(row, i) in visible"
            :id="`note-row-${row.key}`"
            :key="row.key"
            role="treeitem"
            :data-key="row.key"
            :data-folder="folderOf(row)"
            :aria-level="row.depth + 1"
            :aria-selected="selection.has(row.key)"
            :aria-expanded="row.type === 'folder' ? row.open : undefined"
            class="absolute inset-x-0 flex h-[26px] touch:h-10 items-center gap-1.5 rounded-sm pr-1.5"
            :class="[
              treeDrag.over && treeDrag.over === folderOf(row) ? 'bg-accent-soft' : selection.has(row.key) ? 'bg-hover' : 'hover:bg-hover',
              row.key === activeKey && 'font-semibold',
              row.key === current && 'group-focus-visible/tree:outline-2 group-focus-visible/tree:-outline-offset-2 group-focus-visible/tree:outline-accent',
            ]"
            :style="{ top: `${(start + i) * HEIGHT}px`, paddingLeft: `${4 + row.depth * 12}px` }"
            @pointerdown="onPointerDown($event, row)"
            @click="onClick($event, row)"
            @mousedown.middle.prevent
            @auxclick="$event.button === 1 && activate(row, 'tab')"
          >
            <ChevronRight v-if="row.type === 'folder'" :size="13" class="shrink-0 text-faint transition-transform" :class="row.open && 'rotate-90'" aria-hidden="true" />
            <span v-else class="w-[13px] shrink-0" />
            <component :is="icon(row)" :size="14" :stroke-width="1.75" class="shrink-0 text-faint" aria-hidden="true" />
            <input
              v-if="notes.renaming === row.key"
              ref="input"
              v-model="draft"
              type="text"
              class="field h-[22px]! min-w-0 flex-1 px-1!"
              spellcheck="false"
              :aria-label="t('notes.shell.tree.renameItem', { name: row.name })"
              @click.stop
              @keydown.enter.stop.prevent="endRename(true)"
              @keydown.esc.stop.prevent="endRename(false)"
              @blur="onBlur"
            />
            <span v-else v-tip="{ text: row.name, side: 'right' }" class="min-w-0 flex-1 truncate">{{ row.name }}</span>
          </div>
        </div>
        <UiEmpty v-if="tree && !rows.length" small :title="t('notes.shell.tree.empty')" :body="t('notes.shell.tree.emptyBody')">
          <button type="button" class="btn" @click="newNote()">{{ t("notes.shell.tree.newNote") }}</button>
        </UiEmpty>
      </div>
    </UiContextMenu>
    <Teleport to="body">
      <div
        v-if="treeDrag.active"
        class="pointer-events-none fixed left-0 top-0 z-[80] max-w-60 truncate rounded-md border border-line bg-raised px-2 py-1 shadow-pop"
        :class="treeDrag.over === null && !treeDrag.outside && 'opacity-60'"
        :style="{ transform: `translate(${treeDrag.x + 12}px, ${treeDrag.y + 10}px)` }"
      >{{ treeDrag.label }}</div>
    </Teleport>
  </div>
</template>
