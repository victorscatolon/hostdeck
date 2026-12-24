<script setup lang="ts">
import { ArrowDown, ArrowUp, LayoutGrid, List, Table2, TriangleAlert } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, useId, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { BaseColumn } from "@/ipc/bindings/BaseColumn";
import type { BaseResult } from "@/ipc/bindings/BaseResult";
import type { BaseRow } from "@/ipc/bindings/BaseRow";
import type { BaseValue } from "@/ipc/bindings/BaseValue";
import { notesBaseQuery } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { openItem, openLink } from "@/lib/notes/actions";
import { BaseFile } from "@/lib/notes/base/edit";
import { writeProperty, type SimpleValue } from "@/lib/notes/base/property";
import { cellKind, sortRows, valueText, type CellKind, type SessionSort } from "@/lib/notes/base/values";
import { useVirtual } from "@/lib/notes/base/virtual";
import { openExternal, splitOf } from "@/lib/notes/markdown/open";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";
import BaseCell from "./BaseCell.vue";
import BaseCover from "./BaseCover.vue";

const props = defineProps<{
  source: string;
  notebookId: string;
  /** Note that shows the base (`this` in the filters), or the base itself. */
  noteId: string | null;
  /** Name of the view shown first. */
  initialView?: string;
  /** Takes the height of the parent, instead of growing up to a limit. */
  fill?: boolean;
}>();
/** Position of the view being shown. */
const view = defineModel<number>("view", { default: 0 });
const { t } = useI18n();
const notes = useNotes();
const ui = useUi();
const uid = useId();

const result = shallowRef<BaseResult | null>(null);
const error = shallowRef<AppError | null>(null);
/** Name chosen by the user; the position alone would point to another view after an edit. */
const chosen = ref<string | null>(props.initialView ?? null);
let turn = 0;
let timer: ReturnType<typeof setTimeout> | undefined;
async function query() {
  clearTimeout(timer);
  const mine = ++turn;
  try {
    const got = await notesBaseQuery(props.notebookId, props.source, chosen.value, props.noteId);
    if (mine !== turn) return;
    result.value = got;
    error.value = null;
    view.value = got.view;
  } catch (e) {
    if (mine === turn) error.value = toAppError(e);
  }
}
const later = (ms: number) => {
  clearTimeout(timer);
  timer = setTimeout(() => void query(), ms);
};
watch(() => [props.notebookId, props.noteId], query, { immediate: true });
watch(() => props.source, () => {
  // The view keeps its name or, if it was renamed or removed, its place.
  const list = BaseFile.parse(props.source)?.views;
  if (list?.length && !list.some((v) => v.name === (chosen.value ?? list[0].name))) chosen.value = list[Math.min(view.value, list.length - 1)].name;
  later(200);
});
watch(() => notes.changes, () => later(300));
watch(view, (at) => {
  if (result.value && at !== result.value.view) pick(at);
});
onBeforeUnmount(() => {
  clearTimeout(timer);
  turn++;
});
function pick(at: number) {
  // A view just added is in the source and not in the result yet.
  chosen.value = result.value?.views[at]?.name ?? BaseFile.parse(props.source)?.views[at]?.name ?? null;
  sort.value = null;
  active.value = null;
  if (scroller.value) scroller.value.scrollTop = 0;
  void query();
}

const current = computed(() => result.value?.views[result.value.view]);
const kind = computed(() => current.value?.kind ?? "table");
const known = computed(() => ["table", "cards", "list"].includes(kind.value));
const ICONS: Record<string, typeof Table2> = { table: Table2, cards: LayoutGrid, list: List };
const columns = computed(() => result.value?.columns ?? []);
const types = computed(() => notes.notebooks.find((n) => n.id === props.notebookId)?.propertyTypes ?? {});
const nameOf = (c: BaseColumn) => (c.id.startsWith("file.") && c.label === c.id.slice(5) && FILE_LABELS.has(c.label) ? t(`notes.base.fileProps.${c.label}`) : c.label);
const FILE_LABELS = new Set(["name", "path", "folder", "ext", "size", "ctime", "mtime", "tags", "links", "backlinks"]);

// Lines: headers of groups, rows of the table or list, or rows of cards.
type Line = { type: "group"; key: BaseValue; count: number } | { type: "row"; row: BaseRow; index: number } | { type: "cards"; rows: BaseRow[]; index: number };
const ROW = 30;
const GROUP = 34;
const CARD_W = 220;
const GAP = 10;
const scroller = ref<HTMLElement | null>(null);
const sort = ref<SessionSort | null>(null);
const perLine = computed(() => Math.max(1, Math.floor((width.value - GAP) / (CARD_W + GAP))));
const hasCover = computed(() => result.value?.groups.some((g) => g.rows.some((r) => r.cover)) ?? false);
const cardHeight = computed(() => (hasCover.value ? 120 : 0) + 20 + Math.max(1, columns.value.length) * 38);
const lines = computed((): Line[] => {
  const out: Line[] = [];
  let index = 0;
  for (const g of result.value?.groups ?? []) {
    if (g.key) out.push({ type: "group", key: g.key, count: g.rows.length });
    const rows = kind.value === "table" ? sortRows(g.rows, columns.value, sort.value) : g.rows;
    if (kind.value === "cards") for (let i = 0; i < rows.length; i += perLine.value) {
      out.push({ type: "cards", rows: rows.slice(i, i + perLine.value), index });
      index += perLine.value;
    }
    else for (const row of rows) out.push({ type: "row", row, index: index++ });
  }
  return out;
});
const { range, offsets, total, width, reveal } = useVirtual(scroller, () => lines.value.map((l) => (l.type === "group" ? GROUP : l.type === "cards" ? cardHeight.value + GAP : ROW)));
const drawn = computed(() => lines.value.slice(...range.value).map((line, i) => ({ line, at: range.value[0] + i, top: offsets.value[range.value[0] + i] })));
const count = computed(() => result.value?.groups.reduce((n, g) => n + g.rows.length, 0) ?? 0);

// Columns
const widths = ref<Record<string, number>>({});
const widthOf = (c: BaseColumn) => widths.value[c.id] ?? (c.id === "file.name" ? 220 : 150);
const template = computed(() => `${columns.value.map((c) => `${widthOf(c)}px`).join(" ")} minmax(0, 1fr)`);
const tableWidth = computed(() => columns.value.reduce((n, c) => n + widthOf(c), 0));
const setWidth = (c: BaseColumn, w: number) => (widths.value = { ...widths.value, [c.id]: Math.min(900, Math.max(60, Math.round(w))) });
function startResize(e: PointerEvent, c: BaseColumn) {
  if (e.button !== 0) return;
  const el = e.currentTarget as HTMLElement;
  const from = widthOf(c);
  el.setPointerCapture(e.pointerId);
  const move = (m: PointerEvent) => setWidth(c, from + m.clientX - e.clientX);
  const stop = () => {
    el.removeEventListener("pointermove", move);
    el.removeEventListener("lostpointercapture", stop);
  };
  el.addEventListener("pointermove", move);
  el.addEventListener("lostpointercapture", stop);
}
function resizeKey(e: KeyboardEvent, c: BaseColumn) {
  if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
  e.preventDefault();
  setWidth(c, widthOf(c) + (e.key === "ArrowLeft" ? -10 : 10));
}
/** Ascending, descending and back to the order of the file. */
function toggleSort(c: BaseColumn) {
  const s = sort.value;
  sort.value = s?.column !== c.id ? { column: c.id, desc: false } : s.desc ? null : { column: c.id, desc: true };
}

// Active cell and editing
const active = ref<{ row: number; col: number } | null>(null);
const editing = ref<{ key: string; col: string; kind: CellKind; text: string; invalid: boolean } | null>(null);
const saving = ref(false);
const lineOfRow = (index: number) => lines.value.findIndex((l) => l.type === "row" && l.index === index);
const rowAt = (index: number) => {
  const l = lines.value[lineOfRow(index)];
  return l?.type === "row" ? l.row : null;
};
const rowKey = (r: BaseRow) => `${r.item.type}:${r.item.id}`;
const samples = computed(() => columns.value.map((_, i) => {
  for (const g of result.value?.groups ?? []) for (const r of g.rows) if (r.values[i].type !== "null") return r.values[i];
  return undefined;
}));
const kindAt = (row: BaseRow, col: number) => {
  const { id } = columns.value[col];
  const name = id.slice(5);
  return cellKind(row, id, row.values[col], Object.hasOwn(types.value, name) ? types.value[name] : undefined, samples.value[col]);
};
const open = (row: BaseRow, e?: Event) => void openItem(row.item, e ? { split: splitOf(e) } : {});
const follow = (row: BaseRow, target: string, e: MouseEvent) => void openLink(props.notebookId, row.item.type === "note" ? row.item.id : null, target, { split: splitOf(e) });

async function save(row: BaseRow, col: number, value: SimpleValue) {
  if (row.item.type !== "note" || saving.value) return;
  saving.value = true;
  try {
    if (await writeProperty(row.item.id, columns.value[col].id.slice(5), value)) await query();
    else ui.toast("error", t("notes.base.cannotEdit"), t("notes.base.cannotEditBody"));
  } catch (e) {
    ui.fail(e);
  } finally {
    saving.value = false;
  }
}
/** What the field shows: links and dates as they are written. */
function editText(value: BaseValue, cell: CellKind): string {
  if (value.type === "null" || value.type === "list" || value.type === "error") return "";
  const raw = String(value.value);
  return cell === "date" ? raw.slice(0, 10) : cell === "datetime" ? raw.replace(" ", "T").slice(0, 16) : raw;
}
function edit(index: number, col: number) {
  const row = rowAt(index);
  if (!row) return;
  active.value = { row: index, col };
  const value = row.values[col];
  const cell = kindAt(row, col);
  if (!cell) {
    if (columns.value[col].id.startsWith("file.")) open(row);
    return;
  }
  if (cell === "checkbox") return void save(row, col, !(value.type === "bool" && value.value));
  editing.value = { key: rowKey(row), col: columns.value[col].id, kind: cell, text: editText(value, cell), invalid: false };
}
function finish(row: BaseRow, col: number, refocus: boolean) {
  const e = editing.value;
  if (!e) return;
  const text = e.text.trim();
  if (e.kind === "number" && text && !Number.isFinite(Number(text))) {
    // Leaving with something that is not a number gives up; Enter stays to correct it.
    if (refocus) return void (e.invalid = true);
    editing.value = null;
    return;
  }
  editing.value = null;
  const next = e.kind === "text" ? e.text : text;
  if (next !== editText(row.values[col], e.kind)) void save(row, col, e.kind === "number" ? (text ? Number(text) : null) : next || null);
  if (refocus) scroller.value?.focus();
}
function cancel() {
  editing.value = null;
  scroller.value?.focus();
}
const vCellFocus = { mounted: (el: HTMLInputElement) => (el.focus(), el.type === "text" && el.select()) };
const inputType = (k: CellKind) => (k === "date" ? "date" : k === "datetime" ? "datetime-local" : "text");

function onKey(e: KeyboardEvent) {
  if (e.target !== scroller.value || !known.value || !count.value || e.ctrlKey || e.metaKey || e.altKey) return;
  const cols = kind.value === "table" ? columns.value.length : 1;
  const across = kind.value === "cards" ? perLine.value : 1;
  const at = active.value ?? { row: -1, col: 0 };
  const last = count.value - 1;
  const page = Math.max(1, Math.floor((scroller.value?.clientHeight ?? 300) / (kind.value === "cards" ? cardHeight.value : ROW)) - 2) * across;
  let { row, col } = at;
  switch (e.key) {
    case "ArrowDown": row += row < 0 ? 1 : across; break;
    case "ArrowUp": row -= across; break;
    case "ArrowRight": if (kind.value === "cards") row++; else col++; break;
    case "ArrowLeft": if (kind.value === "cards") row--; else col--; break;
    case "Home": row = 0; break;
    case "End": row = last; break;
    case "PageDown": row += page; break;
    case "PageUp": row -= page; break;
    case "Enter": case "F2": case " ":
      if (at.row < 0) return;
      e.preventDefault();
      if (kind.value === "table") edit(at.row, at.col);
      else openAt(at.row);
      return;
    default: return;
  }
  e.preventDefault();
  active.value = { row: Math.min(last, Math.max(0, row)), col: Math.min(cols - 1, Math.max(0, col)) };
  const line = lines.value.findIndex((l) => (l.type === "row" && l.index === active.value!.row) || (l.type === "cards" && active.value!.row >= l.index && active.value!.row < l.index + l.rows.length));
  if (line === 0 || (line === 1 && lines.value[0].type === "group")) scroller.value!.scrollTop = 0;
  else reveal(line, headHeight.value, footHeight.value);
  void nextTick(() => document.getElementById(activeId.value ?? "")?.scrollIntoView({ block: "nearest", inline: "nearest" }));
}
function openAt(index: number) {
  for (const l of lines.value) {
    if (l.type === "row" && l.index === index) return open(l.row);
    if (l.type === "cards" && index >= l.index && index < l.index + l.rows.length) return open(l.rows[index - l.index]);
  }
}
const hasSummary = computed(() => columns.value.some((c) => c.summary !== null));
const headHeight = computed(() => (kind.value === "table" ? ROW : 0));
const footHeight = computed(() => (kind.value === "table" && hasSummary.value ? ROW : 0));
const cellId = (row: number, col = 0) => `${uid}-${row}-${col}`;
const activeId = computed(() => (active.value ? cellId(active.value.row, active.value.col) : undefined));
const isActive = (row: number, col = 0) => active.value?.row === row && active.value.col === col;
const ariaSort = (c: BaseColumn) => (sort.value?.column !== c.id ? "none" : sort.value.desc ? "descending" : "ascending");
/** The height of the content, for a base in the middle of a text. */
const natural = computed(() => total.value + headHeight.value + footHeight.value + (kind.value === "cards" ? GAP : 0) + 12);
</script>
<template>
  <div class="flex min-w-0 flex-col" :class="fill ? 'h-full' : 'rounded-md border border-line bg-bg'">
    <header class="flex min-h-[34px] shrink-0 flex-wrap items-center gap-1 border-b border-line px-2">
      <div v-if="result" role="tablist" :aria-label="$t('notes.base.views')" class="flex min-w-0 flex-wrap items-center gap-0.5">
        <button v-for="(v, i) in result.views" :key="i" type="button" role="tab" :aria-selected="i === result.view" class="flex h-6 items-center gap-1.5 rounded-md px-2" :class="i === result.view ? 'bg-accent-soft font-semibold' : 'text-muted hover:bg-hover'" @click="pick(i)">
          <component :is="ICONS[v.kind] ?? TriangleAlert" :size="13" aria-hidden="true" /><span class="max-w-40 truncate">{{ v.name }}</span>
        </button>
      </div>
      <span class="flex-1" />
      <span v-if="result && known" class="px-1 text-xs tabular-nums text-muted" role="status">{{ $t("notes.base.results", { n: result.total }, result.total) }}</span>
      <slot name="tools" />
    </header>
    <details v-if="result?.warnings.length" class="shrink-0 border-b border-line bg-panel px-3 py-1.5 text-muted">
      <summary>{{ $t("notes.base.warnings", { n: result.warnings.length }, result.warnings.length) }}</summary>
      <ul class="selectable mt-1 max-h-32 list-disc overflow-y-auto pl-5 font-mono text-xs"><li v-for="(w, i) in result.warnings" :key="i">{{ w }}</li></ul>
    </details>
    <div v-if="error" role="alert" class="shrink-0 p-3">
      <template v-if="error.code === 'invalidInput'">
        <p class="font-semibold text-danger">{{ $t("notes.base.invalid") }}</p>
        <p class="selectable mt-1 whitespace-pre-wrap font-mono text-xs text-muted [overflow-wrap:anywhere]">{{ error.message }}</p>
      </template>
      <UiError v-else :error="error" inline @retry="query" />
    </div>
    <p v-else-if="!result" class="flex items-center gap-2 p-3 text-muted"><UiSpinner />{{ $t("common.loading") }}</p>
    <UiEmpty v-else-if="!known" small :title="$t('notes.base.unsupported', { kind })" :body="$t('notes.base.unsupportedBody')" />
    <UiEmpty v-else-if="!count" small :title="$t('notes.base.empty')" :body="$t('notes.base.emptyBody')" />
    <div
      v-show="result && known && count && !error"
      ref="scroller"
      class="relative overflow-auto outline-offset-[-2px]"
      :class="fill && 'min-h-0 flex-1'"
      :style="fill ? undefined : { height: `${Math.min(480, natural)}px` }"
      tabindex="0"
      :role="kind === 'table' ? 'grid' : 'listbox'"
      :aria-label="$t('notes.base.table', { name: current?.name ?? '' })"
      :aria-rowcount="kind === 'table' ? count + 1 : undefined"
      :aria-colcount="kind === 'table' ? columns.length : undefined"
      :aria-activedescendant="activeId"
      @keydown="onKey"
    >
      <div v-if="kind === 'table'" role="row" aria-rowindex="1" class="sticky top-0 z-10 grid border-b border-line bg-panel" :style="{ gridTemplateColumns: template, minWidth: `${tableWidth}px`, height: `${ROW}px` }">
        <div v-for="(c, i) in columns" :key="c.id" role="columnheader" :aria-colindex="i + 1" :aria-sort="ariaSort(c)" class="relative flex min-w-0 items-center border-r border-line">
          <button type="button" class="flex h-full min-w-0 flex-1 items-center gap-1 px-2 text-left font-semibold outline-offset-[-2px]" :title="$t('notes.base.sortBy', { name: nameOf(c) })" @click="toggleSort(c)">
            <span class="truncate">{{ nameOf(c) }}</span>
            <component :is="sort.desc ? ArrowDown : ArrowUp" v-if="sort?.column === c.id" :size="12" class="shrink-0 text-accent" aria-hidden="true" />
          </button>
          <div role="separator" tabindex="0" aria-orientation="vertical" :aria-label="$t('notes.base.resize', { name: nameOf(c) })" :aria-valuenow="widthOf(c)" aria-valuemin="60" aria-valuemax="900" class="absolute -right-1 top-0 z-10 h-full w-2 cursor-col-resize touch-none hover:bg-accent-soft focus-visible:bg-accent-soft" @pointerdown.stop.prevent="startResize($event, c)" @keydown="resizeKey($event, c)" />
        </div>
      </div>
      <div class="relative" :style="{ height: `${total}px`, minWidth: kind === 'table' ? `${tableWidth}px` : undefined }">
        <template v-for="{ line, at, top } in drawn" :key="line.type === 'row' ? rowKey(line.row) : `${line.type}-${at}`">
          <div v-if="line.type === 'group'" role="presentation" class="absolute left-0 flex w-full items-end gap-2 border-b border-line px-2 pb-1.5" :style="{ transform: `translateY(${top}px)`, height: `${GROUP}px` }">
            <span class="truncate font-semibold">{{ valueText(line.key) || $t("notes.base.noGroup") }}</span><span class="text-xs tabular-nums text-faint">{{ line.count }}</span>
          </div>
          <div v-else-if="line.type === 'row' && kind === 'table'" role="row" :aria-rowindex="line.index + 2" class="absolute left-0 grid w-full border-b border-line hover:bg-hover/50" :style="{ transform: `translateY(${top}px)`, gridTemplateColumns: template, height: `${ROW}px` }">
            <div
              v-for="(c, i) in columns"
              :id="cellId(line.index, i)"
              :key="c.id"
              role="gridcell"
              :aria-colindex="i + 1"
              :aria-readonly="!kindAt(line.row, i)"
              class="flex min-w-0 items-center border-r border-line px-2"
              :class="[isActive(line.index, i) && 'cell-on', line.row.values[i].type === 'number' && 'justify-end']"
              @click="active = { row: line.index, col: i }; kindAt(line.row, i) === 'checkbox' && edit(line.index, i)"
              @dblclick="edit(line.index, i)"
            >
              <input
                v-if="editing && editing.key === rowKey(line.row) && editing.col === c.id"
                v-model="editing.text"
                v-cell-focus
                :type="inputType(editing.kind)"
                :inputmode="editing.kind === 'number' ? 'decimal' : undefined"
                class="field -mx-1.5 h-6! px-1.5!"
                :aria-label="$t('notes.base.editCell', { name: nameOf(c) })"
                :aria-invalid="editing.invalid"
                :title="editing.invalid ? $t('notes.base.invalidNumber') : undefined"
                @click.stop
                @dblclick.stop
                @keydown.stop
                @keydown.enter.prevent="finish(line.row, i, true)"
                @keydown.esc.prevent="cancel"
                @blur="finish(line.row, i, false)"
              />
              <BaseCell v-else :value="line.row.values[i]" :self="c.id === 'file.name'" @go="open(line.row, $event)" @open="(target, e) => follow(line.row, target, e)" @browse="openExternal" />
            </div>
          </div>
          <div v-else-if="line.type === 'row'" :id="cellId(line.index)" role="option" :aria-selected="isActive(line.index)" class="absolute left-0 flex w-full items-center gap-3 px-3 hover:bg-hover/50" :class="isActive(line.index) && 'cell-on'" :style="{ transform: `translateY(${top}px)`, height: `${ROW}px` }" @click="active = { row: line.index, col: 0 }" @dblclick="open(line.row)">
            <span class="size-1 shrink-0 rounded-full bg-edge" aria-hidden="true" />
            <template v-for="(c, i) in columns" :key="c.id">
              <span v-if="line.row.values[i].type !== 'null'" class="flex min-w-0 items-center" :class="i > 0 && 'text-muted'"><BaseCell :value="line.row.values[i]" :self="c.id === 'file.name'" @go="open(line.row, $event)" @open="(target, e) => follow(line.row, target, e)" @browse="openExternal" /></span>
            </template>
          </div>
          <div v-else class="absolute left-0 grid w-full" :style="{ transform: `translateY(${top + GAP}px)`, gridTemplateColumns: `repeat(${perLine}, minmax(0, 1fr))`, gap: `${GAP}px`, padding: `0 ${GAP}px`, height: `${cardHeight}px` }">
            <article v-for="(row, k) in line.rows" :id="cellId(line.index + k)" :key="rowKey(row)" role="option" :aria-selected="isActive(line.index + k)" class="flex min-w-0 flex-col overflow-hidden rounded-lg border border-line bg-raised hover:border-edge" :class="isActive(line.index + k) && 'cell-on'" @click="active = { row: line.index + k, col: 0 }" @dblclick="open(row)">
              <div v-if="hasCover" class="h-[120px] shrink-0 overflow-hidden border-b border-line"><BaseCover :cover="row.cover" :notebook-id="notebookId" :from="row.item.type === 'note' ? row.item.id : null" /></div>
              <dl class="flex min-h-0 flex-1 flex-col gap-1 p-2.5">
                <div v-for="(c, i) in columns" :key="c.id" class="min-w-0">
                  <dt v-if="c.id !== 'file.name'" class="truncate text-2xs text-faint">{{ nameOf(c) }}</dt>
                  <dd class="flex h-[18px] min-w-0 items-center"><BaseCell :value="row.values[i]" :self="c.id === 'file.name'" @go="open(row, $event)" @open="(target, e) => follow(row, target, e)" @browse="openExternal" /></dd>
                </div>
              </dl>
            </article>
          </div>
        </template>
      </div>
      <div v-if="kind === 'table' && hasSummary" role="row" :aria-rowindex="count + 2" class="sticky bottom-0 z-10 grid border-t border-line bg-panel" :style="{ gridTemplateColumns: template, minWidth: `${tableWidth}px`, height: `${ROW}px` }">
        <div v-for="c in columns" :key="c.id" role="gridcell" class="flex min-w-0 items-center justify-end px-2 text-muted"><span class="truncate tabular-nums">{{ c.summary }}</span></div>
      </div>
    </div>
  </div>
</template>
<style scoped>
.cell-on {
  outline: 1px solid var(--accent);
  outline-offset: -1px;
}
[tabindex="0"]:focus .cell-on {
  outline-width: 2px;
  outline-offset: -2px;
}
</style>
