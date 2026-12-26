<script setup lang="ts">
import { ArrowUp, ChevronDown, Download, Eye, EyeOff, File, FilePlus, FileSymlink, Folder, FolderInput, FolderPlus, House, RefreshCw, Search, SquareTerminal, Upload, X } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, useId, watch } from "vue";
import { useI18n } from "vue-i18n";
import EnvBadge from "@/components/EnvBadge.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { FileEntry } from "@/ipc/bindings/FileEntry";
import type { FileRef } from "@/ipc/bindings/FileRef";
import * as ipc from "@/ipc/commands";
import { openEditor, openLocalTerminal, openTerminal } from "@/lib/actions";
import { copyText } from "@/lib/clipboard";
import { toAppError } from "@/lib/errors";
import { drag, registerPanel, startFileDrag, type DropItem } from "@/lib/file-drag";
import { arrange, isDir, type FileSort } from "@/lib/file-list";
import { formatBytes, formatDate, formatNumber } from "@/lib/format";
import { isSsh } from "@/lib/host";
import { bring, take } from "@/lib/phone-files";
import { isAndroid, isTouch, rowHeight } from "@/lib/platform";
import { crumbs, dirName, formatMode, isInside, joinPath, sideKey } from "@/lib/paths";
import { useEntities } from "@/stores/entities";
import { useTransfers } from "@/stores/transfers";
import { useUi } from "@/stores/ui";
import ChmodDialog from "./ChmodDialog.vue";

const props = defineProps<{ start: FileRef; label: string; other: () => FileRef | null; active: boolean }>();
const emit = defineEmits<{ navigated: [ref: FileRef]; activate: [] }>();
const { t } = useI18n();
const ui = useUi();
const entities = useEntities();
const transfers = useTransfers();
const uid = useId();

const side = ref(props.start.side);
const path = ref(props.start.path);
const entries = ref<FileEntry[]>([]);
const loading = ref(false);
const error = ref<AppError | null>(null);
const back = ref<string[]>([]);
const sort = ref<FileSort>("name");
const desc = ref(false);
const hidden = ref(localStorage.getItem("ui.hiddenFiles") === "1");
const filter = ref("");
const filtering = ref(false);
/** Recursive search: replaces the list with the results until it is closed. */
const found = ref<FileEntry[] | null>(null);
const searching = ref(false);
let searchOp = "";

const env = computed(() => (side.value.type === "remote" ? entities.hostEnv(side.value.hostId) : "none"));
const places = computed(() => [{ value: "local", label: t(isAndroid ? "device.local" : "files.local") }, ...entities.lists.host.map((h) => ({ value: h.id, label: h.name }))]);
const place = computed({
  get: () => (side.value.type === "local" ? "local" : side.value.hostId),
  set: (v) => {
    side.value = v === "local" ? { type: "local" } : { type: "remote", hostId: v };
    back.value = [];
    entries.value = [];
    void go("", false);
  },
});
const ref_ = (p: string): FileRef => ({ side: side.value, path: p });

let ticket = 0;
async function load(target: string, keep: boolean): Promise<boolean> {
  const mine = ++ticket;
  loading.value = true;
  try {
    const listing = await ipc.fileList(ref_(target));
    if (mine !== ticket) return false;
    path.value = listing.path;
    entries.value = listing.entries;
    error.value = null;
    const paths = new Set(listing.entries.map((e) => e.path));
    selected.value = keep ? new Set([...selected.value].filter((p) => paths.has(p))) : new Set();
    if (!keep) {
      cursor.value = 0;
      anchor = 0;
      if (scroller.value) scroller.value.scrollTop = 0;
    }
    emit("navigated", ref_(listing.path));
    return true;
  } catch (e) {
    if (mine === ticket) error.value = toAppError(e);
    return false;
  } finally {
    if (mine === ticket) loading.value = false;
  }
}
async function go(target: string, remember = true) {
  const from = path.value;
  stopSearch();
  filter.value = "";
  if ((await load(target, false)) && remember && from && from !== path.value) back.value = [...back.value.slice(-50), from];
}
const refresh = () => load(path.value, true);
async function up() {
  const from = path.value;
  if (from === "/" || from === "") return;
  await go(dirName(from));
  const at = view.value.findIndex((e) => e.path === from);
  if (at >= 0) selectOnly(at);
}
async function goBack() {
  const previous = back.value.at(-1);
  if (previous === undefined) return;
  back.value = back.value.slice(0, -1);
  await go(previous, false);
}

// Virtual list: fixed-height rows, only the visible ones in the DOM.
const ROW = rowHeight(24);
const scroller = ref<HTMLElement | null>(null);
const scroll = reactive({ top: 0, height: 400 });
const view = computed(() => arrange(found.value ?? entries.value, { sort: sort.value, desc: desc.value, hidden: hidden.value, filter: filter.value }));
const windowed = computed(() => {
  const first = Math.max(0, Math.floor(scroll.top / ROW) - 6);
  return view.value.slice(first, Math.ceil((scroll.top + scroll.height) / ROW) + 6).map((entry, i) => ({ entry, index: first + i }));
});
const onScroll = () => scroller.value && (scroll.top = scroller.value.scrollTop);
let observer: ResizeObserver | undefined;

const selected = ref(new Set<string>());
const cursor = ref(0);
let anchor = 0;
const chosen = computed(() => view.value.filter((e) => selected.value.has(e.path)));
const chosenSize = computed(() => chosen.value.reduce((a, e) => a + (isDir(e) ? 0 : e.size), 0));
watch(view, (v) => (cursor.value = Math.min(cursor.value, Math.max(0, v.length - 1))));

function reveal(index: number) {
  const el = scroller.value;
  if (!el) return;
  if (index * ROW < el.scrollTop) el.scrollTop = index * ROW;
  else if ((index + 1) * ROW > el.scrollTop + el.clientHeight) el.scrollTop = (index + 1) * ROW - el.clientHeight;
}
function selectOnly(index: number) {
  const entry = view.value[index];
  if (!entry) return;
  cursor.value = anchor = index;
  selected.value = new Set([entry.path]);
  void nextTick(() => reveal(index));
}
function selectRange(index: number) {
  const [a, b] = [Math.min(anchor, index), Math.max(anchor, index)];
  selected.value = new Set(view.value.slice(a, b + 1).map((e) => e.path));
  cursor.value = index;
  reveal(index);
}
function toggle(index: number) {
  const next = new Set(selected.value);
  const p = view.value[index].path;
  if (!next.delete(p)) next.add(p);
  selected.value = next;
  cursor.value = anchor = index;
}
function onRowDown(e: PointerEvent, index: number) {
  if (isTouch(e)) return;
  const entry = view.value[index];
  if (e.shiftKey) selectRange(index);
  else if (e.ctrlKey || e.metaKey) toggle(index);
  else if (!selected.value.has(entry.path)) selectOnly(index);
  else if (e.button === 0) {
    // A click on an item already selected only narrows the selection if it does not become a drag.
    addEventListener("pointerup", () => !drag.active && selectOnly(index), { once: true, capture: true });
    cursor.value = index;
  }
  startFileDrag(e, ref_(path.value), () => chosen.value, (n) => t("files.items", { n }, n));
}

/** With a finger: a tap opens, holding selects, and with something selected a tap selects more. */
function onTap(e: MouseEvent, index: number) {
  if (!isTouch(e)) return;
  if (selected.value.size) return toggle(index);
  cursor.value = index;
  void activate(view.value[index]);
}
function onHold(index: number) {
  if (isAndroid && !selected.value.has(view.value[index].path)) toggle(index);
}
async function bringHere(directory: boolean) {
  const items = await bring(directory);
  if (items.length) await enqueue(items, ref_(path.value));
}
const isSql = (e: FileEntry) => /\.sql$/i.test(e.name) && !isDir(e);
async function activate(entry: FileEntry | undefined) {
  if (!entry) return;
  if (isDir(entry)) return go(entry.path);
  if (entry.size > 5 * 1024 * 1024 && !(await ui.confirm({ title: t("files.bigTitle", { size: formatBytes(entry.size) }), body: t("files.bigBody"), confirmLabel: t("files.openAnyway") }))) return;
  openEditor(ref_(entry.path));
}

async function guarded(action: () => Promise<unknown>) {
  try {
    await action();
  } catch (e) {
    ui.fail(e);
  }
  await refresh();
}
async function create(kind: "dir" | "file") {
  const name = await ui.prompt({ title: t(kind === "dir" ? "files.newFolder" : "files.newFile"), label: t("common.name"), confirmLabel: t("common.create") });
  if (!name) return;
  const target = ref_(joinPath(path.value, name));
  await guarded(() => (kind === "dir" ? ipc.fileCreateDir(target) : ipc.fileCreate(target)));
  const at = view.value.findIndex((e) => e.name === name);
  if (at >= 0) selectOnly(at);
}
async function rename(entry: FileEntry) {
  const name = await ui.prompt({ title: t("files.rename"), label: t("common.name"), value: entry.name, selectStem: !isDir(entry), confirmLabel: t("files.rename") });
  if (name && name !== entry.name) await guarded(() => ipc.fileRename(ref_(entry.path), joinPath(dirName(entry.path), name)));
}
async function remove(list: FileEntry[]) {
  if (!list.length) return;
  const production = env.value === "production";
  const ok = await ui.confirm({
    title: t("files.deleteTitle", { n: list.length }, list.length),
    body: t(production ? "files.deleteProd" : list.some(isDir) ? "files.deleteDirs" : "common.cannotUndo"),
    items: list.slice(0, 20).map((e) => e.path).concat(list.length > 20 ? [t("files.andMore", { n: list.length - 20 })] : []),
    confirmLabel: t("common.delete"),
    danger: true,
  });
  if (ok) await guarded(() => ipc.fileDelete(list.map((e) => ref_(e.path))));
}
function send(list: FileEntry[]) {
  const target = props.other();
  if (!target || !list.length) return;
  void enqueue(list.map((e) => ({ ref: ref_(e.path), name: e.name })), target);
}
async function enqueue(items: DropItem[], target: FileRef) {
  const same = (i: DropItem) => sideKey(i.ref.side) === sideKey(target.side);
  // Dropping on the folder itself, or a folder inside itself, does nothing.
  const valid = items.filter((i) => !same(i) || (dirName(i.ref.path) !== target.path && !isInside(i.ref.path, target.path)));
  if (!valid.length) return;
  try {
    await transfers.enqueue(valid.map((i) => ({ source: i.ref, target: { side: target.side, path: joinPath(target.path, i.name) }, policy: "ask" })));
    ui.dockOpen = true;
  } catch (e) {
    ui.fail(e);
  }
}

async function searchDeep() {
  const text = await ui.prompt({ title: t("files.searchTitle"), label: t("files.searchLabel"), hint: t("files.searchHint", { path: path.value }), confirmLabel: t("files.search") });
  if (!text) return;
  stopSearch();
  const op = (searchOp = crypto.randomUUID());
  found.value = [];
  searching.value = true;
  selected.value = new Set();
  try {
    await ipc.fileSearch(ref_(path.value), text, op, (batch) => {
      if (op === searchOp && found.value) found.value = [...found.value, ...batch];
    });
  } catch (e) {
    if (op === searchOp) ui.fail(e);
  } finally {
    if (op === searchOp) searching.value = false;
  }
}
function stopSearch() {
  if (searching.value) void ipc.opCancel(searchOp).catch(() => undefined);
  searchOp = "";
  searching.value = false;
  found.value = null;
}

const chmod = ref<FileEntry[] | null>(null);
/** An FTP host has no terminal. */
const hasTerminal = computed(() => side.value.type === "local" ? !isAndroid : isSsh(entities.hostById.get(side.value.hostId)));
const terminalHere = (dir: string) => (side.value.type === "remote" ? openTerminal(side.value.hostId, dir) : openLocalTerminal(null, dir));
const menu = computed<MenuItem[]>(() => {
  const list = chosen.value;
  const one = list.length === 1 ? list[0] : undefined;
  if (!list.length)
    return [
      ...(isAndroid
        ? [
            { label: t("device.bring"), icon: Upload, run: () => void bringHere(false).catch(ui.fail) },
            { label: t("device.bringFolder"), icon: FolderInput, run: () => void bringHere(true).catch(ui.fail) },
            { separator: true },
          ]
        : []),
      { label: t("files.newFolder"), icon: FolderPlus, shortcut: "F7", run: () => void create("dir") },
      { label: t("files.newFile"), icon: FilePlus, run: () => void create("file") },
      { separator: true },
      { label: t("files.search"), icon: Search, run: () => void searchDeep() },
      ...(hasTerminal.value ? [{ label: t("files.terminalHere"), icon: SquareTerminal, run: () => terminalHere(path.value) }] : []),
      { label: t("files.refresh"), icon: RefreshCw, run: () => void refresh() },
    ];
  return [
    ...(one ? [{ label: t(isDir(one) ? "files.open" : "files.edit"), shortcut: "Enter", run: () => void activate(one) }] : []),
    ...(one && !isDir(one) && side.value.type === "remote" && !isAndroid ? [{ label: t("files.editExternal"), run: () => void ipc.fileEditExternal(ref_(one.path)).catch(ui.fail) }] : []),
    ...(one && isSql(one) ? [{ label: t("runSql.menu"), run: () => void ui.open("pickDatabase", { file: ref_(one.path) }) }] : []),
    ...(one && isDir(one) && hasTerminal.value ? [{ label: t("files.terminalHere"), icon: undefined, run: () => terminalHere(one.path) }] : []),
    { separator: true },
    ...(isAndroid ? [{ label: t("device.take"), icon: Download, run: () => void take(list.map((e) => ({ ref: ref_(e.path), name: e.name, folder: isDir(e) }))).catch(ui.fail) }] : []),
    { label: t("files.copyToOther"), shortcut: "F5", disabled: !props.other(), run: () => send(list) },
    ...(one ? [{ label: t("files.rename"), shortcut: "F2", run: () => void rename(one) }] : []),
    { label: t("files.permissions"), disabled: list.every((e) => e.mode === null), run: () => (chmod.value = list) },
    { label: t("files.copyPath"), run: () => void copyText(list.map((e) => e.path).join("\n")) },
    { separator: true },
    { label: t("common.delete"), shortcut: "Del", danger: true, run: () => void remove(list) },
  ];
});

let typed = "";
let typedTimer: ReturnType<typeof setTimeout> | undefined;
function onKey(e: KeyboardEvent) {
  const last = view.value.length - 1;
  const page = Math.max(1, Math.floor(scroll.height / ROW) - 1);
  const to = { ArrowDown: cursor.value + 1, ArrowUp: cursor.value - 1, PageDown: cursor.value + page, PageUp: cursor.value - page, Home: 0, End: last }[e.key];
  const mod = e.ctrlKey || e.metaKey;
  if (to !== undefined && !e.altKey) {
    const at = Math.max(0, Math.min(last, to));
    if (e.shiftKey) selectRange(at);
    else if (mod) reveal((cursor.value = at));
    else selectOnly(at);
  } else if (e.key === "Enter") void activate(view.value[cursor.value]);
  else if (e.key === "Backspace" || (e.altKey && e.key === "ArrowUp")) void up();
  else if (e.altKey && e.key === "ArrowLeft") void goBack();
  else if (e.key === " ") toggle(cursor.value);
  else if (e.key === "F2" && chosen.value.length === 1) void rename(chosen.value[0]);
  else if (e.key === "F5") send(chosen.value);
  else if (e.key === "F7") void create("dir");
  else if (e.key === "Delete") void remove(chosen.value);
  else if (e.key === "Escape") {
    if (found.value) stopSearch();
    else selected.value = new Set();
  } else if (mod && e.key.toLowerCase() === "a") selected.value = new Set(view.value.map((x) => x.path));
  else if (mod && e.key.toLowerCase() === "r") void refresh();
  else if (e.key.length === 1 && !mod && !e.altKey) {
    // Typing the start of the name jumps to it.
    clearTimeout(typedTimer);
    typedTimer = setTimeout(() => (typed = ""), 700);
    typed += e.key.toLowerCase();
    const at = view.value.findIndex((x) => x.name.toLowerCase().startsWith(typed));
    if (at >= 0) selectOnly(at);
  } else return;
  e.preventDefault();
}

const editingPath = ref<string | null>(null);
const pathInput = ref<HTMLInputElement | null>(null);
async function editPath() {
  editingPath.value = path.value;
  await nextTick();
  pathInput.value?.select();
}
function submitPath() {
  const target = editingPath.value?.trim();
  editingPath.value = null;
  if (target) void go(target);
}
const filterInput = ref<HTMLInputElement | null>(null);
async function openFilter() {
  filtering.value = true;
  await nextTick();
  filterInput.value?.focus();
}
function closeFilter() {
  filtering.value = false;
  filter.value = "";
  scroller.value?.focus();
}
function sortBy(column: FileSort) {
  if (sort.value === column) desc.value = !desc.value;
  else {
    sort.value = column;
    desc.value = column === "size" || column === "modified";
  }
}
function toggleHidden() {
  hidden.value = !hidden.value;
  localStorage.setItem("ui.hiddenFiles", hidden.value ? "1" : "0");
}
const columns: { id: FileSort; cls: string }[] = [
  { id: "name", cls: "min-w-0 flex-1" },
  { id: "size", cls: "w-[76px] justify-end" },
  { id: "modified", cls: "w-[126px] @max-[430px]:hidden" },
  { id: "mode", cls: "w-[84px] @max-[540px]:hidden" },
];

let refreshTimer: ReturnType<typeof setTimeout> | undefined;
const offs = [
  registerPanel(uid, { dir: () => (error.value || !path.value ? null : ref_(path.value)), drop: (items, target) => void enqueue(items, target) }),
  transfers.onDone((x) => {
    if (sideKey(x.target.side) !== sideKey(side.value) || dirName(x.target.path) !== path.value) return;
    clearTimeout(refreshTimer);
    refreshTimer = setTimeout(() => void refresh(), 300);
  }),
];
onMounted(() => {
  observer = new ResizeObserver(() => scroller.value && (scroll.height = scroller.value.clientHeight));
  if (scroller.value) observer.observe(scroller.value);
  void go(props.start.path, false);
});
onBeforeUnmount(() => {
  ticket++;
  stopSearch();
  clearTimeout(refreshTimer);
  clearTimeout(typedTimer);
  observer?.disconnect();
  offs.forEach((f) => f());
});
defineExpose({ current: () => (error.value || !path.value ? null : ref_(path.value)), at: () => ref_(path.value), focus: () => scroller.value?.focus(), openFilter, refresh });
</script>
<template>
  <section
    class="@container relative flex min-h-0 min-w-0 flex-col"
    :aria-label="label"
    :data-drop-panel="uid"
    @pointerdown.capture="emit('activate')"
    @focusin="emit('activate')"
  >
    <div class="flex h-[34px] touch:h-11 shrink-0 items-center gap-0.5 border-b border-line px-1.5" :class="active ? 'bg-panel' : ''">
      <UiSelect v-model="place" quiet class="w-auto! min-w-0 max-w-[190px] shrink font-semibold" :options="places" :label="t('files.place')" />
      <EnvBadge :env="env" />
      <span class="flex-1" />
      <IconButton v-if="isAndroid" :icon="Upload" :size="14" :label="t('device.bring')" @click="bringHere(false).catch(ui.fail)" />
      <IconButton :icon="House" :size="14" :label="t('files.home')" @click="go('')" />
      <IconButton :icon="RefreshCw" :size="14" :label="t('files.refresh')" combo="Ctrl+R" @click="refresh" />
      <IconButton :icon="Search" :size="14" :label="t('files.search')" @click="searchDeep" />
      <IconButton :icon="hidden ? Eye : EyeOff" :size="14" :label="t(hidden ? 'files.hideHidden' : 'files.showHidden')" :on="hidden" @click="toggleHidden" />
      <IconButton :icon="FolderPlus" :size="14" :label="t('files.newFolder')" combo="F7" @click="create('dir')" />
      <IconButton v-if="hasTerminal" :icon="SquareTerminal" :size="14" :label="t('files.terminalHere')" @click="terminalHere(path)" />
    </div>
    <div class="flex h-[30px] touch:h-10 shrink-0 items-center border-b border-line px-1.5">
      <IconButton :icon="ArrowUp" :size="14" :label="t('files.up')" combo="Backspace" :disabled="path === '/' || !path" @click="up" />
      <form v-if="editingPath !== null" class="flex-1" @submit.prevent="submitPath">
        <input ref="pathInput" v-model="editingPath" type="text" class="field h-6 font-mono text-xs" spellcheck="false" :aria-label="t('files.path')" @blur="editingPath = null" @keydown.esc.stop="editingPath = null" />
      </form>
      <nav v-else class="flex min-w-0 flex-1 items-center overflow-hidden font-mono text-xs" :aria-label="t('files.path')" @dblclick="editPath">
        <!-- If it fits, it sits on the left; without room, it cuts the start and keeps the current folder visible. -->
        <span class="flex min-w-0 flex-1 justify-end overflow-hidden"><span class="mr-auto flex shrink-0 items-center">
          <template v-for="(c, i) in crumbs(path)" :key="c.path"><span v-if="i > 1" class="text-faint">/</span><button type="button" class="rounded-sm px-1 py-0.5 text-muted last:text-text hover:bg-hover" @click="go(c.path)">{{ c.label }}</button></template>
        </span></span>
        <button type="button" class="ml-1 rounded-sm px-1.5 py-0.5 text-faint hover:bg-hover hover:text-text" @click="editPath">{{ t("files.editPath") }}</button>
      </nav>
      <UiSpinner v-if="loading" class="mx-1.5 text-muted" />
    </div>
    <div v-if="found" role="status" class="flex shrink-0 items-center gap-2 border-b border-line bg-accent-soft px-3 py-1">
      <UiSpinner v-if="searching" /><span class="flex-1">{{ t("files.found", { n: formatNumber(found.length) }, found.length) }}</span>
      <button type="button" class="btn h-[22px]! text-xs" @click="stopSearch">{{ t(searching ? "common.cancel" : "files.closeSearch") }}</button>
    </div>
    <div class="flex h-[24px] shrink-0 items-center gap-2 border-b border-line pl-[30px] pr-3 text-xs text-muted">
      <button v-for="c in columns" :key="c.id" type="button" class="flex items-center gap-0.5 hover:text-text" :class="c.cls" @click="sortBy(c.id)">
        {{ t(`files.column.${c.id}`) }}<ChevronDown v-if="sort === c.id" :size="11" :class="!desc && 'rotate-180'" :aria-label="t(desc ? 'common.descending' : 'common.ascending')" />
      </button>
    </div>
    <UiError v-if="error" :error="error" @retry="refresh"><button v-if="back.length" type="button" class="btn" @click="goBack">{{ t("common.back") }}</button></UiError>
    <UiContextMenu :items="menu">
      <div
        v-show="!error"
        ref="scroller"
        role="listbox"
        aria-multiselectable="true"
        tabindex="0"
        :aria-label="`${label}: ${path}`"
        :aria-activedescendant="view.length ? `${uid}-${cursor}` : undefined"
        class="relative min-h-0 flex-1 overflow-y-auto focus-visible:-outline-offset-2"
        :class="drag.overPanel === uid && !drag.overDir && 'bg-accent-soft'"
        @scroll.passive="onScroll"
        @keydown="onKey"
        @pointerdown.self="!isTouch($event) && (selected = new Set())"
        @click.self="selected = new Set()"
      >
        <div :style="{ height: `${view.length * ROW}px` }" class="pointer-events-none absolute inset-x-0 top-0" />
        <div
          v-for="{ entry, index } in windowed"
          :id="`${uid}-${index}`"
          :key="entry.path"
          role="option"
          :aria-selected="selected.has(entry.path)"
          :aria-posinset="index + 1"
          :aria-setsize="view.length"
          :data-drop-dir="isDir(entry) ? entry.path : undefined"
          class="absolute inset-x-0 flex h-6 touch:h-10 items-center gap-2 px-3"
          :class="[
            selected.has(entry.path) ? 'bg-accent-soft' : 'hover:bg-hover',
            index === cursor && active && 'shadow-[inset_0_0_0_1px_var(--edge)]',
            drag.overDir === entry.path && drag.overPanel === uid && 'shadow-[inset_0_0_0_2px_var(--accent)]!',
            entry.hidden && 'text-muted',
          ]"
          :style="{ transform: `translateY(${index * ROW}px)` }"
          @pointerdown="onRowDown($event, index)"
          @click="onTap($event, index)"
          @contextmenu="onHold(index)"
          @dblclick="!isAndroid && activate(entry)"
        >
          <span class="flex min-w-0 flex-1 items-center gap-1.5">
            <Folder v-if="entry.kind === 'dir'" :size="14" class="shrink-0 text-accent" fill="currentColor" fill-opacity="0.18" aria-hidden="true" />
            <FileSymlink v-else-if="entry.kind === 'symlink'" :size="14" class="shrink-0 text-muted" :aria-label="t('files.symlink')" />
            <File v-else :size="14" class="shrink-0 text-faint" aria-hidden="true" />
            <span class="truncate" :title="found ? entry.path : entry.name">{{ found ? entry.path : entry.name }}</span>
          </span>
          <span class="w-[76px] shrink-0 text-right text-xs tabular-nums text-muted">{{ isDir(entry) ? "" : formatBytes(entry.size) }}</span>
          <span class="w-[126px] shrink-0 text-xs tabular-nums text-muted @max-[430px]:hidden">{{ formatDate(entry.modified) }}</span>
          <span class="w-[84px] shrink-0 font-mono text-2xs text-faint @max-[540px]:hidden" :title="[entry.owner, entry.group].filter(Boolean).join(':')">{{ entry.mode === null ? "" : formatMode(entry.mode) }}</span>
        </div>
        <UiEmpty v-if="!view.length && !loading && !searching" small class="pointer-events-none" :title="t(filter || found ? 'files.noMatch' : 'files.empty')" :body="filter || found || isAndroid ? undefined : t('files.emptyBody')" />
      </div>
    </UiContextMenu>
    <footer class="flex h-[26px] shrink-0 items-center gap-2 border-t border-line px-3 text-xs text-muted">
      <template v-if="filtering">
        <input ref="filterInput" v-model="filter" type="text" class="field h-5 max-w-52 text-xs" :placeholder="t('files.filter')" :aria-label="t('files.filter')" @keydown.esc.stop="closeFilter" @keydown.down.prevent="scroller?.focus()" />
        <button type="button" class="icon-btn size-5!" :aria-label="t('common.close')" @click="closeFilter"><X :size="12" aria-hidden="true" /></button>
      </template>
      <span class="flex-1 truncate tabular-nums">{{ chosen.length ? t("files.selected", { n: formatNumber(chosen.length), size: formatBytes(chosenSize) }, chosen.length) : t("files.count", { n: formatNumber(view.length) }, view.length) }}</span>
    </footer>
    <ChmodDialog v-if="chmod" :side="side" :entries="chmod" @close="chmod = null" @done="refresh" />
  </section>
</template>
