<script setup lang="ts">
import { Braces, ChevronRight, Columns3, Database, Eye, Folder, Key, ListTree, RefreshCw, Table } from "@lucide/vue";
import { computed, nextTick, onMounted, reactive, ref, type Component } from "vue";
import { useI18n } from "vue-i18n";
import { isAndroid } from "@/lib/platform";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import type { DbNode } from "@/ipc/bindings/DbNode";
import type { DbNodeKind } from "@/ipc/bindings/DbNodeKind";
import type { TableRef } from "@/ipc/bindings/TableRef";
import { dbChildren } from "@/ipc/commands";
import { copyText } from "@/lib/clipboard";
import { ENGINES } from "@/lib/engines";
import { toAppError } from "@/lib/errors";
import { includes } from "@/lib/fuzzy";

const props = defineProps<{ sessionId: string; driver: DbDriver; readOnly: boolean }>();
const emit = defineEmits<{ openTable: [t: TableRef, type: string | null]; ddl: [t: TableRef]; export: [t: TableRef]; importCsv: [t: TableRef]; refresh: [] }>();
const { t } = useI18n();

interface Item {
  key: string;
  node: DbNode;
  depth: number;
  parent: Item | null;
  schema: string | null;
}
interface Branch {
  loading: boolean;
  error: AppError | null;
  children: Item[] | null;
}
const engine = computed(() => ENGINES[props.driver]);
const branches = reactive(new Map<string, Branch>());
const open = ref(new Set<string>([""]));
const filter = ref("");
const focused = ref("");
const tree = ref<HTMLElement | null>(null);
const keyOf = (path: string[]) => path.join("\u0000");

async function load(parent: Item | null) {
  const key = parent?.key ?? "";
  branches.set(key, { loading: true, error: null, children: branches.get(key)?.children ?? null });
  try {
    const nodes = await dbChildren(props.sessionId, parent?.node.path ?? []);
    const children = nodes.map((node): Item => ({
      key: keyOf(node.path),
      node,
      depth: parent ? parent.depth + 1 : 0,
      parent,
      // The path is opaque: the schema comes from the ancestor. Where there are no schemas, the
      // database plays that role; a SQLite file is a single one.
      schema: node.kind === "schema" || (node.kind === "database" && props.driver !== "sqlite") ? node.name : (parent?.schema ?? null),
    }));
    branches.set(key, { loading: false, error: null, children });
    // A single path does not deserve a click: it opens by itself.
    if (children.length === 1 && children[0].node.hasChildren && ["database", "schema"].includes(children[0].node.kind)) await toggle(children[0], true);
  } catch (e) {
    branches.set(key, { loading: false, error: toAppError(e), children: null });
  }
}
async function toggle(item: Item, on = !open.value.has(item.key)) {
  if (!item.node.hasChildren) return;
  const next = new Set(open.value);
  if (on) next.add(item.key);
  else next.delete(item.key);
  open.value = next;
  if (on && !branches.get(item.key)?.children) await load(item);
}
async function refresh() {
  branches.clear();
  open.value = new Set([""]);
  emit("refresh");
  await load(null);
}
onMounted(() => load(null));

type Line = { type: "item"; item: Item } | { type: "loading" | "empty"; key: string; depth: number } | { type: "error"; key: string; depth: number; error: AppError; parent: Item | null };
const lines = computed<Line[]>(() => {
  const out: Line[] = [];
  const walk = (key: string, depth: number, parent: Item | null) => {
    const branch = branches.get(key);
    if (!branch) return;
    if (branch.error) return void out.push({ type: "error", key, depth, error: branch.error, parent });
    if (!branch.children) return void out.push({ type: "loading", key, depth });
    if (!branch.children.length) return void out.push({ type: "empty", key, depth });
    for (const item of branch.children) {
      const leafy = item.node.kind === "table" || item.node.kind === "view" || item.node.kind === "routine";
      if (filter.value.trim() && leafy && !includes(item.node.name, filter.value)) continue;
      out.push({ type: "item", item });
      if (open.value.has(item.key)) walk(item.key, item.depth + 1, item);
    }
  };
  walk("", 0, null);
  return out;
});
const items = computed(() => lines.value.flatMap((l) => (l.type === "item" ? [l.item] : [])));
const tabStop = computed(() => (items.value.some((i) => i.key === focused.value) ? focused.value : items.value[0]?.key));

const ICONS: Record<DbNodeKind, Component> = {
  database: Database, schema: ListTree, tableFolder: Folder, viewFolder: Folder, routineFolder: Folder, table: Table, view: Eye,
  columnFolder: Folder, indexFolder: Folder, keyFolder: Folder, column: Columns3, index: ListTree, key: Key, routine: Braces,
};
const FOLDERS = new Set<DbNodeKind>(["tableFolder", "viewFolder", "routineFolder", "columnFolder", "indexFolder", "keyFolder"]);
/** Folder names belong to the UI, not to the database. */
const labelOf = (n: DbNode) => {
  if (n.kind === "tableFolder" && props.driver === "mongodb") return t("tree.collectionFolder");
  if (n.kind === "tableFolder" && props.driver === "redis") return t("tree.redisKeyFolder");
  return FOLDERS.has(n.kind) ? t(`tree.${n.kind}`) : n.name;
};
const isTable = (i: Item) => i.node.kind === "table" || i.node.kind === "view";
const openTable = (i: Item) => emit("openTable", refOf(i), i.node.detail);
const refOf = (i: Item): TableRef => ({ schema: i.schema, name: i.node.name });
function menuFor(i: Item): MenuItem[] {
  const base: MenuItem[] = [
    { label: t("tree.copyName"), run: () => void copyText(i.node.name) },
    ...(i.node.hasChildren ? [{ label: t("files.refresh"), run: () => void toggle(i, true).then(() => load(i)) }] : []),
  ];
  if (!isTable(i)) return base;
  return [
    { label: t("tree.openData"), shortcut: "Enter", run: () => openTable(i) },
    ...(engine.value.ddl ? [{ label: t("tree.ddl"), run: () => emit("ddl", refOf(i)) }] : []),
    { separator: true },
    // A Redis key may be in another database: it is exported from its result.
    ...(props.driver === "redis" ? [] : [{ label: t("export.title"), run: () => emit("export", refOf(i)) }]),
    ...(i.node.kind === "table" && engine.value.edit ? [{ label: t("csv.title"), disabled: props.readOnly, run: () => emit("importCsv", refOf(i)) }] : []),
    { separator: true },
    ...base,
  ];
}
async function focusItem(i: Item | null | undefined) {
  if (!i) return;
  focused.value = i.key;
  await nextTick();
  tree.value?.querySelector<HTMLElement>('[role="treeitem"][tabindex="0"]')?.focus();
}
function onKey(e: KeyboardEvent, i: Item) {
  const at = items.value.indexOf(i);
  const isOpen = open.value.has(i.key);
  if (e.key === "ArrowDown") void focusItem(items.value[at + 1]);
  else if (e.key === "ArrowUp") void focusItem(items.value[at - 1]);
  else if (e.key === "Home") void focusItem(items.value[0]);
  else if (e.key === "End") void focusItem(items.value.at(-1));
  else if (e.key === "ArrowRight") void (i.node.hasChildren && !isOpen ? toggle(i, true) : focusItem(items.value[at + 1]));
  else if (e.key === "ArrowLeft") void (isOpen ? toggle(i, false) : focusItem(i.parent));
  else if (e.key === "Enter") void (isTable(i) ? openTable(i) : toggle(i));
  else if (e.key === " ") void toggle(i);
  else return;
  e.preventDefault();
}
</script>
<template>
  <div class="flex h-full flex-col">
    <div class="flex items-center gap-1 p-1.5">
      <input v-model="filter" type="text" class="field h-6 text-xs" :placeholder="t('tree.filter')" :aria-label="t('tree.filter')" spellcheck="false" @keydown.esc="filter = ''" />
      <IconButton :icon="RefreshCw" :size="13" :label="t('files.refresh')" @click="refresh" />
    </div>
    <div ref="tree" role="tree" :aria-label="t('tree.label')" class="min-h-0 flex-1 overflow-auto px-1 pb-3">
      <template v-for="l in lines" :key="l.type === 'item' ? l.item.key : `${l.type}:${l.key}`">
        <UiContextMenu v-if="l.type === 'item'" :items="menuFor(l.item)">
          <div
            role="treeitem"
            :aria-level="l.item.depth + 1"
            :aria-expanded="l.item.node.hasChildren ? open.has(l.item.key) : undefined"
            :tabindex="l.item.key === tabStop ? 0 : -1"
            class="flex h-[23px] touch:h-10 items-center gap-1 rounded-sm pr-1.5 hover:bg-hover focus-visible:-outline-offset-2"
            :style="{ paddingLeft: `${2 + l.item.depth * 12}px` }"
            @focus="focused = l.item.key"
            @click="isTable(l.item) ? isAndroid && openTable(l.item) : toggle(l.item)"
            @dblclick="!isAndroid && isTable(l.item) && openTable(l.item)"
            @keydown="onKey($event, l.item)"
          >
            <span class="grid w-4 touch:h-10 touch:w-7 shrink-0 place-items-center" @click.stop="toggle(l.item)" @dblclick.stop>
              <UiSpinner v-if="branches.get(l.item.key)?.loading" :size="11" />
              <ChevronRight v-else-if="l.item.node.hasChildren" :size="12" class="text-faint transition-transform" :class="open.has(l.item.key) && 'rotate-90'" aria-hidden="true" />
            </span>
            <component :is="ICONS[l.item.node.kind]" :size="13" :stroke-width="1.75" class="shrink-0" :class="isTable(l.item) ? 'text-accent' : 'text-faint'" aria-hidden="true" />
            <span class="shrink-0" :class="FOLDERS.has(l.item.node.kind) && 'text-muted'">{{ labelOf(l.item.node) }}</span>
            <span v-if="l.item.node.detail" class="truncate pl-1 font-mono text-2xs text-faint" :title="l.item.node.detail">{{ l.item.node.detail }}</span>
          </div>
        </UiContextMenu>
        <div v-else-if="l.type === 'error'" role="alert" class="py-1 pr-2 text-xs" :style="{ paddingLeft: `${20 + l.depth * 12}px` }"><span class="text-danger">{{ l.error.message || t(`errors.${l.error.code}.title`) }}</span> <button type="button" class="text-accent hover:underline" @click="load(l.parent)">{{ t("common.retry") }}</button></div>
        <div v-else class="flex h-[23px] touch:h-10 items-center gap-1.5 text-xs text-faint" :style="{ paddingLeft: `${20 + l.depth * 12}px` }"><template v-if="l.type === 'loading'"><UiSpinner :size="11" />{{ t("common.loading") }}</template><template v-else>{{ t("tree.empty") }}</template></div>
      </template>
      <p v-if="filter && !items.length" class="px-3 py-3 text-muted">{{ t("sidebar.nothing") }}</p>
    </div>
  </div>
</template>
