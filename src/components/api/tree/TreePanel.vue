<script setup lang="ts">
import { ChevronRight, FileWarning, Folder, FolderOpen, Plus } from "@lucide/vue";
import { computed, nextTick, onMounted, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import { rowHeight } from "@/lib/platform";
import { useVirtualRows } from "@/components/notes/sidebar/virtual";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ApiExample } from "@/ipc/bindings/ApiExample";
import type { ApiItemRef } from "@/ipc/bindings/ApiItemRef";
import type { ApiRequestKind } from "@/ipc/bindings/ApiRequestKind";
import type { AppError } from "@/ipc/bindings/AppError";
import * as ipc from "@/ipc/commands";
import { newApiFolder } from "@/lib/api/collections/defaults";
import { locateFolder, openRunner } from "@/lib/api/collections/actions";
import { failApi } from "@/lib/api/errors";
import { methodClass, methodLabel } from "@/lib/api/method";
import { canMoveInto, dropPlace, folderKey, folderPath, levels, refOf, requestKey, treeRows, type DropPlace, type TreeRow } from "@/lib/api/tree";
import { shortUrl } from "@/lib/api/url";
import { copyText } from "@/lib/clipboard";
import { toAppError } from "@/lib/errors";
import { vTip } from "@/lib/tooltip";
import { useApi } from "@/stores/api";
import { useUi } from "@/stores/ui";
import { requestDrag, startRequestDrag } from "./drag";

const props = defineProps<{ collectionId: string; current: string | null }>();
const emit = defineEmits<{ open: [requestId: string]; create: [kind: ApiRequestKind, folderId: string | null]; example: [example: ApiExample]; removed: [ids: string[]] }>();
const { t } = useI18n();
const api = useApi();
const ui = useUi();
const ROW = rowHeight(25);

const collection = computed(() => api.collectionById.get(props.collectionId));
const tree = computed(() => api.treeOf(props.collectionId));
const error = ref<AppError | null>(null);
async function load() {
  error.value = null;
  try {
    await api.ensureTree(props.collectionId);
  } catch (e) {
    error.value = toAppError(e);
  }
}
onMounted(load);

const filter = ref("");
const open = ref(new Set<string>());
const examples = shallowRef<ReadonlyMap<string, ApiExample[]>>(new Map());
const forest = computed(() => levels(tree.value?.folders ?? [], tree.value?.requests ?? []));
const rows = computed(() => treeRows(forest.value, { open: open.value, filter: filter.value, examples: examples.value }));
const box = ref<HTMLElement | null>(null);
const { start, end, total, onScroll, show } = useVirtualRows(box, () => rows.value.length, ROW);

async function loadExamples(requestId: string) {
  examples.value = new Map(examples.value).set(requestId, await ipc.apiExamples(props.collectionId, requestId));
}
// The examples of the open requests may have changed too.
watch(tree, () => {
  for (const r of tree.value?.requests ?? []) if (r.examples && open.value.has(requestKey(r.id))) void loadExamples(r.id).catch(failApi);
});
function toggle(row: TreeRow, on = !open.value.has(row.key)) {
  if (row.type === "example" || (row.type === "request" && !row.request.examples)) return;
  const next = new Set(open.value);
  if (on) next.add(row.key);
  else next.delete(row.key);
  open.value = next;
  if (on && row.type === "request") void loadExamples(row.request.id).catch(failApi);
}
/** Opens the folders above the request and shows it. */
async function reveal(id: string) {
  const request = tree.value?.requests.find((r) => r.id === id);
  if (!request) return;
  open.value = new Set([...open.value, ...folderPath(tree.value!.folders, request.folderId).map((f) => folderKey(f.id))]);
  await nextTick();
  show(rows.value.findIndex((r) => r.key === requestKey(id)), true);
}
watch([() => props.current, () => tree.value !== undefined], ([id, ready]) => id && ready && void reveal(id), { immediate: true });

const focused = ref("");
const tabStop = computed(() => (rows.value.some((r) => r.key === focused.value) ? focused.value : (rows.value.find((r) => props.current && r.key === requestKey(props.current))?.key ?? rows.value[0]?.key)));
async function focusRow(i: number) {
  const row = rows.value[i] as TreeRow | undefined;
  if (!row) return;
  focused.value = row.key;
  show(i);
  await nextTick();
  box.value?.querySelector<HTMLElement>(`[data-key="${CSS.escape(row.key)}"]`)?.focus();
}
const activate = (row: TreeRow) => (row.type === "folder" ? toggle(row) : row.type === "request" ? emit("open", row.request.id) : emit("example", row.example));
function onKey(e: KeyboardEvent, row: TreeRow) {
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  const at = rows.value.indexOf(row);
  const expandable = row.type === "folder" || (row.type === "request" && row.request.examples > 0);
  const isOpen = row.type !== "example" && row.open;
  if (e.key === "ArrowDown") void focusRow(at + 1);
  else if (e.key === "ArrowUp") void focusRow(at - 1);
  else if (e.key === "Home") void focusRow(0);
  else if (e.key === "End") void focusRow(rows.value.length - 1);
  else if (e.key === "ArrowRight") void (expandable && !isOpen ? toggle(row, true) : focusRow(at + 1));
  else if (e.key === "ArrowLeft") void (isOpen && !filter.value ? toggle(row, false) : focusRow(rows.value.findIndex((r) => r.key === row.parent)));
  else if (e.key === "Enter" || e.key === " ") activate(row);
  else if (e.key === "F2") void rename(row);
  else if (e.key === "Delete") void remove(row);
  else return;
  e.preventDefault();
}

// Actions
const run = async (action: () => Promise<unknown>) => {
  try {
    await action();
    await api.loadTree(props.collectionId);
  } catch (e) {
    failApi(e);
  }
};
const nameOf = (row: TreeRow) => (row.type === "folder" ? row.folder.name : row.type === "request" ? row.request.name || shortUrl(row.request.url) || t("api.pane.request.untitled") : row.example.name);
async function rename(row: TreeRow) {
  const name = await ui.prompt({ title: t("api.pane.tree.rename"), label: t("common.name"), value: nameOf(row) });
  if (!name || name === nameOf(row)) return;
  await run(async () => {
    if (row.type === "folder") return ipc.apiFolderSave({ ...row.folder, name });
    if (row.type === "example") {
      await ipc.apiExampleSave({ ...row.example, name });
      return loadExamples(row.requestId);
    }
    const doc = await ipc.apiRequestGet(props.collectionId, row.request.id);
    await ipc.apiRequestSave({ ...doc.request, name }, doc.revision);
    // Saving drops the unsaved edit, which has nothing to do with the name.
    if (doc.draft) await ipc.apiDraftSet(props.collectionId, row.request.id, { ...doc.draft, name });
  });
}
async function remove(row: TreeRow) {
  const inside = row.type === "folder" ? countIn(row.folder.id) : 0;
  const body = [inside ? t("api.pane.tree.deleteInside", { n: inside }, inside) : "", t("common.cannotUndo")].filter(Boolean).join(" ");
  if (!(await ui.confirm({ title: t("api.pane.tree.deleteTitle", { name: nameOf(row) }), body, confirmLabel: t("common.delete"), danger: true }))) return;
  const at = rows.value.findIndex((r) => r.key === row.key);
  await run(async () => {
    if (row.type === "example") {
      await ipc.apiExampleDelete(props.collectionId, row.example.id);
      return loadExamples(row.requestId);
    }
    await ipc.apiItemsDelete(props.collectionId, [refOf(row)!]);
    emit("removed", row.type === "request" ? [row.request.id] : idsIn(row.folder.id));
  });
  void focusRow(Math.min(at, rows.value.length - 1));
}
function idsIn(folderId: string, seen = new Set<string>()): string[] {
  if (seen.has(folderId)) return [];
  seen.add(folderId);
  const level = forest.value.get(folderId);
  return level ? [...level.requests.map((r) => r.id), ...level.folders.flatMap((f) => idsIn(f.id, seen))] : [];
}
const countIn = (folderId: string) => idsIn(folderId).length;
const duplicate = (item: ApiItemRef) =>
  run(async () => {
    const copy = await ipc.apiItemDuplicate(props.collectionId, item);
    await api.loadTree(props.collectionId);
    if (copy.type === "request") emit("open", copy.id);
  });
const copyCurl = async (id: string) => {
  try {
    const doc = await ipc.apiRequestGet(props.collectionId, id);
    await copyText(await ipc.apiCode({ request: doc.draft ?? doc.request, environmentId: api.activeEnvironment(props.collectionId)?.id ?? null, hostId: api.callHost(props.collectionId) }, "curl", false));
    ui.ok(t("api.pane.code.copied"), t("api.pane.code.copiedBody"));
  } catch (e) {
    failApi(e);
  }
};
const move = (item: ApiItemRef, place: DropPlace) => run(() => ipc.apiItemsMove(props.collectionId, [item], place.folderId, place.before));
function moveTo(row: TreeRow) {
  const item = refOf(row)!;
  const folders = tree.value!.folders;
  const from = row.type === "folder" ? row.folder.parentId : row.type === "request" ? row.request.folderId : null;
  const items = [
    ...(from === null ? [] : [{ id: "", label: t("api.pane.save.root") }]),
    ...folders.filter((f) => f.id !== from && canMoveInto(folders, [item], f.id)).map((f) => ({ id: f.id, label: folderPath(folders, f.id).map((x) => x.name).join(" / ") })).sort((a, b) => a.label.localeCompare(b.label)),
  ];
  if (!items.length) return ui.info(t("api.pane.tree.nowhere"));
  ui.open("notesPick", { title: t("api.pane.tree.moveTitle", { name: nameOf(row) }), items, resolve: (id) => id !== null && void move(item, { folderId: id || null, before: null }) });
}
const newFolder = (parentId: string | null) => ui.open("apiFolder", { value: newApiFolder(props.collectionId, parentId) });
const creators = (folderId: string | null): MenuItem[] => [
  { label: t("api.pane.tree.newRequest"), run: () => emit("create", "http", folderId) },
  { label: t("api.pane.tree.newWebSocket"), run: () => emit("create", "webSocket", folderId) },
  { label: t("api.pane.tree.newGrpc"), run: () => emit("create", "grpc", folderId) },
  { label: t("api.pane.tree.newFolder"), run: () => newFolder(folderId) },
];
function menuFor(row: TreeRow): MenuItem[] {
  const last: MenuItem[] = [{ label: t("api.pane.tree.rename"), shortcut: "F2", run: () => void rename(row) }];
  const del: MenuItem = { label: t("common.delete"), shortcut: "Del", danger: true, run: () => void remove(row) };
  if (row.type === "example") return [{ label: t("api.pane.tree.open"), shortcut: "Enter", run: () => activate(row) }, { separator: true }, ...last, del];
  const item = refOf(row)!;
  const common = [...last, { label: t("common.duplicate"), run: () => void duplicate(item) }, { label: t("api.pane.tree.move"), run: () => moveTo(row) }, { separator: true }, del];
  if (row.type === "folder") return [...creators(row.folder.id), { separator: true }, { label: t("api.pane.tree.run"), run: () => openRunner(props.collectionId, [{ id: row.folder.id, folder: true }]) }, { label: t("api.pane.tree.editFolder"), run: () => ui.open("apiFolder", { value: row.folder }) }, ...common];
  return [{ label: t("api.pane.tree.open"), shortcut: "Enter", run: () => activate(row) }, ...(row.request.kind === "http" ? [{ label: t("api.pane.code.copyCurl"), run: () => void copyCurl(row.request.id) }] : []), { separator: true }, ...common];
}

// Dragging
function startDrag(e: PointerEvent, row: TreeRow) {
  const item = refOf(row);
  if (!item || filter.value.trim()) return;
  startRequestDrag(e, {
    box: box.value!,
    item,
    label: nameOf(row),
    placeAt: (y) => {
      const place = dropPlace(rows.value, Math.floor(y / ROW), (y % ROW) / ROW, item);
      if (!place || (place.before?.type === item.type && place.before.id === item.id) || !canMoveInto(tree.value!.folders, [item], place.folderId)) return null;
      return place;
    },
    linger: (id) => (open.value = new Set([...open.value, folderKey(id)])),
    drop: (place) => void move(item, place),
  });
}
const isBefore = (row: TreeRow) => {
  const before = requestDrag.active ? requestDrag.place?.before : null;
  return !!before && row.key === (before.type === "folder" ? folderKey(before.id) : requestKey(before.id));
};
const isInside = (row: TreeRow) => requestDrag.active && !!requestDrag.place && !requestDrag.place.before && row.type === "folder" && requestDrag.place.folderId === row.folder.id;
defineExpose({ newFolder });
</script>
<template>
  <div class="flex h-full flex-col">
    <div class="flex items-center gap-1 p-1.5">
      <input v-model="filter" type="text" class="field h-6 text-xs" :placeholder="t('api.pane.tree.filter')" :aria-label="t('api.pane.tree.filterLabel')" spellcheck="false" @keydown.esc="filter = ''" @keydown.down.prevent="focusRow(0)" />
      <UiMenu :items="creators(null)" align="end"><IconButton :icon="Plus" :size="14" :label="t('api.pane.tree.new')" /></UiMenu>
    </div>
    <div v-if="collection?.link?.error" role="note" class="mx-1.5 mb-1.5 rounded-md bg-danger-soft px-2 py-1.5 text-xs">
      <p>{{ t("api.pane.tree.gone") }}</p><p class="selectable mt-0.5 font-mono text-muted [overflow-wrap:anywhere]">{{ collection.link.path }}</p>
      <button type="button" class="btn mt-1.5 h-[22px]! px-2! text-xs" @click="locateFolder(collection)">{{ t("api.shell.link.locate") }}</button>
    </div>
    <UiError v-else-if="error" class="m-2" :error="error" inline @retry="load" />
    <p v-if="!tree && !error && !collection?.link?.error" class="flex items-center gap-2 px-3 py-2 text-xs text-muted"><UiSpinner :size="11" />{{ t("common.loading") }}</p>
    <template v-if="tree && !error">
      <details v-if="tree.problems.length" class="group/problems mx-1.5 mb-1.5 rounded-md bg-danger-soft px-2 py-1.5 text-xs">
        <summary class="flex cursor-default list-none items-center gap-1 font-medium [&::-webkit-details-marker]:hidden"><ChevronRight :size="12" class="shrink-0 group-open/problems:rotate-90" aria-hidden="true" /><FileWarning :size="12" class="shrink-0 text-danger" aria-hidden="true" />{{ t("api.pane.tree.problems", { n: tree.problems.length }, tree.problems.length) }}</summary>
        <ul class="selectable mt-1 max-h-40 overflow-y-auto"><li v-for="p in tree.problems" :key="p.path" class="py-1"><p class="font-mono [overflow-wrap:anywhere]">{{ p.path }}{{ p.line === null ? "" : `:${p.line}` }}</p><p class="text-muted [overflow-wrap:anywhere]">{{ p.message }}</p></li></ul>
      </details>
      <UiEmpty v-if="!tree.folders.length && !tree.requests.length" small :title="t('api.pane.tree.empty')" :body="t('api.pane.tree.emptyBody')"><button type="button" class="btn" @click="emit('create', 'http', null)">{{ t("api.pane.tree.newRequest") }}</button><button type="button" class="btn btn-quiet" @click="ui.open('apiImport', { collectionId })">{{ t("api.pane.tree.import") }}</button></UiEmpty>
      <UiContextMenu v-else :items="creators(null)">
        <div ref="box" role="tree" :aria-label="t('api.pane.tree.label')" class="min-h-0 flex-1 overflow-y-auto px-1 pb-6" :class="requestDrag.active && requestDrag.place && !requestDrag.place.folderId && !requestDrag.place.before && 'bg-accent-soft/40'" @scroll="onScroll">
          <div class="relative" :style="{ height: `${total}px` }">
            <UiContextMenu v-for="(row, i) in rows.slice(start, end)" :key="row.key" :items="menuFor(row)">
              <div
                v-tip="row.type === 'request' ? { text: row.request.name, detail: `${row.request.method} ${row.request.url}`, side: 'right' } : null"
                role="treeitem"
                :data-key="row.key"
                :aria-level="row.depth + 1"
                :aria-expanded="row.type === 'folder' || (row.type === 'request' && row.request.examples) ? row.open : undefined"
                :aria-selected="row.type === 'request' && row.request.id === current"
                :tabindex="row.key === tabStop ? 0 : -1"
                class="absolute inset-x-0 flex items-center gap-1 rounded-sm pr-1.5 focus-visible:-outline-offset-2"
                :class="[row.type === 'request' && row.request.id === current ? 'bg-accent-soft' : 'hover:bg-hover', isInside(row) && 'bg-accent-soft outline-1 outline-accent', isBefore(row) && 'shadow-[inset_0_2px_0_var(--accent)]']"
                :style="{ height: `${ROW}px`, top: `${(start + i) * ROW}px`, paddingLeft: `${2 + row.depth * 12}px` }"
                @focus="focused = row.key"
                @click="activate(row)"
                @contextmenu.stop
                @keydown.self="onKey($event, row)"
                @pointerdown="startDrag($event, row)"
              >
                <span class="grid w-4 shrink-0 place-items-center" @click.stop="row.type === 'example' ? activate(row) : toggle(row)" @pointerdown.stop><ChevronRight v-if="row.type === 'folder' || (row.type === 'request' && row.request.examples)" :size="12" class="text-faint transition-transform" :class="row.open && 'rotate-90'" aria-hidden="true" /></span>
                <template v-if="row.type === 'folder'"><component :is="row.open ? FolderOpen : Folder" :size="13" :stroke-width="1.75" class="shrink-0 text-faint" aria-hidden="true" /><span class="min-w-0 flex-1 truncate pl-0.5">{{ row.folder.name }}</span><span v-if="filter" class="text-2xs tabular-nums text-faint">{{ row.count }}</span></template>
                <template v-else-if="row.type === 'request'"><span class="w-[38px] shrink-0 font-mono text-2xs font-semibold" :class="row.request.id !== current && methodClass(row.request.method, row.request.kind)">{{ methodLabel(row.request.method, row.request.kind) }}</span><span class="min-w-0 flex-1 truncate">{{ nameOf(row) }}</span><span v-if="row.request.draft" class="size-1.5 shrink-0 rounded-full bg-accent" role="img" :aria-label="t('api.pane.request.unsaved')" :title="t('api.pane.request.unsaved')" /></template>
                <template v-else><span class="shrink-0 font-mono text-2xs tabular-nums text-faint">{{ row.example.status }}</span><span class="min-w-0 flex-1 truncate pl-1 text-muted">{{ row.example.name }}</span></template>
              </div>
            </UiContextMenu>
          </div>
          <p v-if="filter && !rows.length" class="px-3 py-3 text-muted">{{ t("sidebar.nothing") }}</p>
        </div>
      </UiContextMenu>
    </template>
    <Teleport to="body"><div v-if="requestDrag.active" class="pointer-events-none fixed z-[70] max-w-60 truncate rounded-md border border-line bg-raised px-2 py-1 text-xs shadow-pop" :style="{ left: `${requestDrag.x + 12}px`, top: `${requestDrag.y + 10}px` }">{{ requestDrag.label }}</div></Teleport>
  </div>
</template>
