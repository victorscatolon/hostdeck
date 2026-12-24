<script setup lang="ts">
import { Bookmark, ChevronDown, ChevronsRight, CircleStop, FileDown, ListFilter, Lock, Play, Plus, RotateCw, Undo2, WandSparkles, X } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { CompletionTable } from "@/ipc/bindings/CompletionTable";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import * as ipc from "@/ipc/commands";
import { displayCombo } from "@/lib/combo";
import { ENGINES } from "@/lib/engines";
import { toAppError } from "@/lib/errors";
import { formatDuration, formatNumber } from "@/lib/format";
import { FILTER_OPS, type FilterOp, type FilterSpec } from "@/lib/grid/data";
import { PendingEdits } from "@/lib/grid/edits";
import { QueryRun } from "@/lib/query-run";
import { defaultSchema } from "@/lib/sql";
import { usePrefs } from "@/stores/prefs";
import { useUi } from "@/stores/ui";
import EditPreviewDialog from "./EditPreviewDialog.vue";
import ExportDialog from "./ExportDialog.vue";
import ResultGrid from "./ResultGrid.vue";
import SqlEditor from "./SqlEditor.vue";

const props = defineProps<{ connection: DbConnection; tables: CompletionTable[]; initial: string; title: string; autoRun: boolean; shown: boolean }>();
const emit = defineEmits<{ change: [sql: string]; save: [sql: string]; executed: [] }>();
const { t } = useI18n();
const engine = computed(() => ENGINES[props.connection.driver]);
const ui = useUi();
const prefs = usePrefs();

const editor = ref<InstanceType<typeof SqlEditor> | null>(null);
const grid = ref<InstanceType<typeof ResultGrid> | null>(null);
const ratio = ref(0.42);
const box = ref<HTMLElement | null>(null);

/** Each tab has its own session: a long query blocks neither the tree nor the other tabs. */
let sessionId: string | null = null;
let opening: Promise<string> | null = null;
let gone = false;
async function session(): Promise<string> {
  if (sessionId) return sessionId;
  opening ??= ipc.dbOpen(props.connection.id).then((id) => {
    if (gone) void ipc.dbClose(id).catch(() => undefined);
    sessionId = id;
    return id;
  });
  try {
    return await opening;
  } finally {
    opening = null;
  }
}

const run = shallowRef<QueryRun | null>(null);
const preparing = ref(false);
const activeIndex = ref(0);
const plan = ref<string | null>(null);
const planError = ref<AppError | null>(null);
let lastSql = "";

const results = computed(() => run.value?.state.results ?? []);
const active = computed(() => results.value[Math.min(activeIndex.value, results.value.length - 1)]);
const busy = computed(() => preparing.value || (!!run.value?.state.running && run.value.state.pausedAt === null));
/** Script stopped at a full page that is not the one of the result on display. */
const pausedElsewhere = computed(() => {
  const at = run.value?.state.pausedAt ?? null;
  return at !== null && at !== active.value?.index ? results.value.findIndex((r) => r.index === at) : -1;
});

const edits = shallowRef(new PendingEdits());
const editVersion = ref(0);
const editing = computed(() => (active.value?.editable && !props.connection.readOnly ? edits.value : null));
const pending = computed(() => (editVersion.value >= 0 ? edits.value.size : 0));
const reviewing = ref(false);
const exporting = ref<{ sql: string; name: string } | null>(null);
const confirmDiscard = async () =>
  !pending.value || (await ui.confirm({ title: t("edits.discardTitle", { n: pending.value }, pending.value), body: t("edits.discardBody"), confirmLabel: t("edits.discard"), danger: true }));
function discard() {
  edits.value.clear();
  editVersion.value++;
}

async function execute(sql: string) {
  if (!sql.trim() || busy.value || !(await confirmDiscard())) return;
  preparing.value = true;
  plan.value = planError.value = null;
  const current = new QueryRun();
  try {
    const id = await session();
    const dangers = await ipc.dbInspect(id, sql);
    const typed = dangers.length ? await ui.confirmDangers(dangers, props.connection) : [];
    if (!typed || gone) return;
    lastSql = sql;
    discard();
    filter.value = null;
    filterOpen.value = false;
    activeIndex.value = 0;
    run.value = current;
    current.queryId = await ipc.dbExecute(id, sql, prefs.value.queryPageSize, typed, (event) => {
      if (gone || run.value !== current) return;
      current.handle(event);
      // Choosing the Redis database has no result to look at.
      if (event.type === "statement" && props.connection.driver === "redis" && /^select\s+\d+$/i.test(current.state.results.at(-2)?.sql ?? "")) activeIndex.value = current.state.results.length - 1;
      if (event.type === "failed") activeIndex.value = current.state.results.findIndex((r) => r.index === event.index);
      if (event.type === "finished") emit("executed");
    });
    if (gone) void ipc.dbCancel(current.queryId).catch(() => undefined);
  } catch (e) {
    const error = toAppError(e);
    if (error.code === "cancelled") return void (current.state.running = false);
    // Session lost: the next execution opens another.
    if (error.code === "network" || error.code === "notFound") sessionId = null;
    run.value = current;
    current.fail(error, sql);
  } finally {
    preparing.value = false;
  }
}
const runCurrent = async () => execute((await editor.value?.current()) ?? "");
const runAll = () => execute(editor.value?.text() ?? "");
async function more() {
  const current = run.value;
  if (!current?.queryId || current.state.pausedAt === null) return;
  const at = current.state.pausedAt;
  current.state.pausedAt = null;
  try {
    await ipc.dbFetchMore(current.queryId);
  } catch (e) {
    current.state.pausedAt = at;
    ui.fail(e);
  }
}
const moreActive = () => run.value?.state.pausedAt === active.value?.index && more();
const stop = () => run.value?.queryId && ipc.dbCancel(run.value.queryId).catch(ui.fail);

async function explain(analyze: boolean) {
  const sql = (await editor.value?.current()) ?? "";
  if (!sql.trim() || busy.value) return;
  if (analyze && !/^\s*select\b/i.test(sql) && !(await ui.confirm({ title: t("explain.analyzeTitle"), body: t("explain.analyzeBody"), confirmLabel: t("explain.analyze"), danger: true }))) return;
  if (!(await confirmDiscard())) return;
  discard();
  preparing.value = true;
  plan.value = planError.value = null;
  try {
    plan.value = await ipc.dbExplain(await session(), sql, analyze);
  } catch (e) {
    planError.value = toAppError(e);
  } finally {
    preparing.value = false;
  }
}
async function format() {
  const { format: run_ } = await import("sql-formatter");
  const languages = { postgres: "postgresql", mysql: "mysql", sqlite: "sqlite", sqlserver: "transactsql", oracle: "plsql", clickhouse: "clickhouse", mongodb: null, redis: null } as const;
  const language = languages[props.connection.driver];
  if (!language) return;
  try {
    editor.value?.replaceSelection((text) => run_(text, { language, keywordCase: "upper", tabWidth: 2 }));
  } catch {
    ui.info(t("query.formatFailed"), t("query.formatFailedBody"));
  }
}

const filterOpen = ref(false);
const filter = ref<FilterSpec | null>(null);
const visibleRows = ref(0);
const draft = ref<{ column: string; op: FilterOp; value: string }>({ column: "", op: "contains", value: "" });
const filterColumns = computed(() => [{ value: "", label: t("grid.anyColumn") }, ...(active.value?.columns?.map((c, i) => ({ value: String(i), label: c.name })) ?? [])]);
const filterOps = computed(() => FILTER_OPS.map((op) => ({ value: op, label: t(`grid.op.${op}`) })));
const needsValue = computed(() => draft.value.op !== "isNull" && draft.value.op !== "notNull");
watch(draft, (d) => {
  filter.value = needsValue.value && !d.value ? null : { column: d.column === "" ? -1 : Number(d.column), op: d.op, value: d.value };
}, { deep: true });
async function toggleFilter() {
  filterOpen.value = !filterOpen.value;
  if (!filterOpen.value) {
    filter.value = null;
    draft.value = { column: "", op: "contains", value: "" };
    grid.value?.focus();
    return;
  }
  await nextTick();
  box.value?.querySelector<HTMLInputElement>("[data-filter-value]")?.focus();
}
watch(activeIndex, () => {
  filter.value = null;
  filterOpen.value = false;
});
async function pickResult(i: number) {
  if (i === activeIndex.value) return;
  if (!(await confirmDiscard())) return;
  discard();
  activeIndex.value = i;
}

function addRow() {
  const columns = active.value?.columns;
  if (!columns || !editing.value) return;
  edits.value.inserts.push(columns.map(() => undefined));
  editVersion.value++;
  void grid.value?.goToLast();
}
const rowEdits = computed(() => {
  const r = active.value;
  return r?.columns && r.editable && editVersion.value >= 0 ? edits.value.toRowEdits(r.columns.map((c) => c.name), r.rows, r.editable.keyColumns) : [];
});
async function applied(rows: number) {
  ui.ok(t("edits.applied", { n: rows }, rows));
  discard();
  await execute(lastSql);
}
const summary = computed(() => {
  const r = active.value;
  if (!r) return "";
  const parts: string[] = [];
  if (r.columns) parts.push(t(r.hasMore ? "results.rowsMore" : "results.rows", { n: formatNumber(r.count) }, r.count));
  if (filter.value && r.columns) parts.push(t("results.filtered", { n: formatNumber(visibleRows.value) }, visibleRows.value));
  if (r.summary && !r.columns) parts.push(t("results.affected", { n: formatNumber(r.summary.affected) }, r.summary.affected));
  if (r.summary) parts.push(formatDuration(r.summary.elapsedMs));
  return parts.join(" · ");
});
const moreItems = computed(() => [
  { label: t("explain.explain"), run: () => void explain(false) },
  ...(engine.value.analyze ? [{ label: t("explain.analyze"), run: () => void explain(true) }] : []),
]);

function resize(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement;
  const rect = box.value!.getBoundingClientRect();
  el.setPointerCapture(e.pointerId);
  const move = (m: PointerEvent) => (ratio.value = Math.min(0.85, Math.max(0.12, (m.clientY - rect.top) / rect.height)));
  el.addEventListener("pointermove", move);
  el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
}
onMounted(() => {
  if (props.shown) editor.value?.focus();
  if (props.autoRun) void runAll();
});
onBeforeUnmount(() => {
  gone = true;
  // Closing the session also cancels on the server whatever is running.
  if (sessionId) void ipc.dbClose(sessionId).catch(() => undefined);
});
defineExpose({
  text: () => editor.value?.text() ?? props.initial,
  focus: () => editor.value?.focus(),
  find: () => (active.value?.columns && box.value?.querySelector("[role=grid]")?.contains(document.activeElement) ? void toggleFilter() : editor.value?.find()),
  canClose: confirmDiscard,
  run: execute,
});
</script>
<template>
  <div ref="box" class="flex h-full flex-col">
    <div class="flex h-[34px] shrink-0 items-center gap-1 border-b border-line px-2">
      <button v-if="!busy" type="button" class="btn btn-primary h-[25px]!" :title="t('query.runHint')" @click="runCurrent"><Play :size="13" aria-hidden="true" />{{ t("query.run") }}</button>
      <button v-else type="button" class="btn h-[25px]!" :disabled="!run?.queryId" @click="stop"><CircleStop :size="13" class="text-danger" aria-hidden="true" />{{ t("query.stop") }}</button>
      <IconButton :icon="ChevronsRight" :label="t('query.runAll')" :combo="displayCombo('Mod+Shift+Enter')" :disabled="busy" @click="runAll" />
      <UiMenu v-if="engine.explain" :items="moreItems"><button type="button" class="btn btn-quiet h-[25px]! px-2!" :disabled="busy">EXPLAIN<ChevronDown :size="12" aria-hidden="true" /></button></UiMenu>
      <span class="flex-1" />
      <span v-if="connection.readOnly" class="flex items-center gap-1 pr-1 text-xs text-muted"><Lock :size="12" aria-hidden="true" />{{ t("db.readOnlyShort") }}</span>
      <IconButton v-if="engine.sql" :icon="WandSparkles" :size="14" :label="t('query.format')" @click="format" />
      <IconButton :icon="Bookmark" :size="14" :label="t('query.save')" :combo="displayCombo('Mod+S')" @click="emit('save', editor?.text() ?? '')" />
    </div>
    <div class="min-h-0" :style="{ flex: `${ratio} 1 0` }">
      <SqlEditor ref="editor" :driver="connection.driver" :tables="tables" :default-schema="defaultSchema(connection)" :initial="initial" :label="title" @run="runCurrent" @run-all="runAll" @save="emit('save', editor?.text() ?? '')" @change="emit('change', $event)" />
    </div>
    <div class="relative h-px shrink-0 bg-line"><div role="separator" aria-orientation="horizontal" tabindex="0" :aria-label="t('tabs.resize')" :aria-valuenow="Math.round(ratio * 100)" class="absolute inset-x-0 -top-[3px] z-10 h-[7px] cursor-row-resize hover:bg-accent/50 focus-visible:bg-accent/50" @pointerdown.prevent="resize" @keydown.up.prevent="ratio = Math.max(0.12, ratio - 0.04)" @keydown.down.prevent="ratio = Math.min(0.85, ratio + 0.04)" /></div>
    <div class="flex min-h-0 flex-col" :style="{ flex: `${1 - ratio} 1 0` }">
      <template v-if="plan !== null || planError">
        <div class="flex h-[30px] shrink-0 items-center border-b border-line pl-3 pr-1"><span class="flex-1 font-semibold">{{ t("explain.plan") }}</span><IconButton :icon="X" :size="13" :label="t('common.close')" @click="((plan = null), (planError = null))" /></div>
        <UiError v-if="planError" class="m-3" :error="planError" inline />
        <pre v-else class="min-h-0 flex-1 overflow-auto px-3 py-2 font-mono text-xs leading-relaxed" tabindex="0">{{ plan }}</pre>
      </template>
      <template v-else-if="active">
        <div class="flex h-[30px] shrink-0 items-center gap-1 border-b border-line px-1.5">
          <div v-if="results.length > 1" role="tablist" :aria-label="t('results.list')" class="flex min-w-0 shrink gap-0.5 overflow-x-auto [scrollbar-width:none]">
            <button v-for="(r, i) in results" :key="i" type="button" role="tab" :aria-selected="r === active" :title="r.sql" class="h-[22px] shrink-0 rounded-sm px-2 text-xs tabular-nums hover:bg-hover aria-selected:bg-accent-soft" :class="r.error && 'font-semibold text-danger'" @click="pickResult(i)">{{ i + 1 }}</button>
          </div>
          <span role="status" class="min-w-0 truncate px-1.5 text-xs tabular-nums text-muted"><UiSpinner v-if="busy" :size="11" class="mr-1 inline" />{{ summary }}</span>
          <button v-if="active.hasMore && !busy" type="button" class="btn btn-quiet h-[22px]! px-2! text-xs text-accent" @click="moreActive">{{ t("results.loadMore") }}</button>
          <span class="flex-1" />
          <template v-if="active.columns">
            <span v-if="!active.editable && engine.edit" class="truncate text-xs text-faint" :title="t('results.notEditableHint')">{{ t("results.notEditable") }}</span>
            <template v-if="pending">
              <button type="button" class="btn btn-quiet h-[22px]! px-2! text-xs" @click="discard"><Undo2 :size="12" aria-hidden="true" />{{ t("edits.discard") }}</button>
              <button type="button" class="btn btn-primary h-[22px]! px-2! text-xs" data-test="review" @click="reviewing = true">{{ t("edits.review", { n: pending }, pending) }}</button>
            </template>
            <IconButton v-if="editing" class="size-6!" :icon="Plus" :size="14" :label="t('grid.addRow')" @click="addRow" />
            <IconButton class="size-6!" :icon="ListFilter" :size="13" :label="t('grid.filter')" :on="filterOpen" @click="toggleFilter" />
            <IconButton class="size-6!" :icon="RotateCw" :size="13" :label="t('query.rerun')" :disabled="busy" @click="execute(lastSql)" />
            <IconButton class="size-6!" :icon="FileDown" :size="14" :label="t('export.title')" :disabled="busy" @click="exporting = { sql: active.sql, name: active.editable?.table.name ?? title }" />
          </template>
        </div>
        <div v-if="filterOpen" class="flex shrink-0 items-center gap-1.5 border-b border-line px-2 py-1">
          <UiSelect v-model="draft.column" class="max-w-44" :options="filterColumns" :label="t('grid.column')" />
          <UiSelect :model-value="draft.op" class="max-w-36" :options="filterOps" :label="t('grid.condition')" @update:model-value="draft.op = $event as FilterOp" />
          <input v-if="needsValue" v-model="draft.value" data-filter-value type="text" class="field max-w-60 font-mono text-xs" :aria-label="t('grid.value')" :placeholder="t('grid.value')" @keydown.esc="toggleFilter" />
          <span class="truncate text-xs text-faint">{{ active.hasMore ? t("grid.filterLoaded") : "" }}</span>
        </div>
        <div v-if="pausedElsewhere >= 0" role="status" class="flex shrink-0 items-center gap-2 border-b border-line bg-accent-soft px-3 py-1 text-xs"><span class="flex-1">{{ t("results.paused", { n: pausedElsewhere + 1 }) }}</span><button type="button" class="btn h-[22px]! text-xs" @click="more">{{ t("results.loadMore") }}</button></div>
        <UiError v-if="active.error" class="m-3" :error="active.error" inline />
        <ResultGrid
          v-if="active.columns"
          :key="`${active.index}`"
          ref="grid"
          class="min-h-0 flex-1"
          :columns="active.columns"
          :rows="active.rows"
          :count="active.count"
          :has-more="active.hasMore"
          :filter="filter"
          :edits="editing"
          :edit-version="editVersion"
          :label="t('results.gridLabel')"
          @more="moreActive"
          @edited="editVersion++"
          @shown="visibleRows = $event"
        />
        <p v-else-if="active.summary" class="p-4">{{ t("results.done") }}</p>
      </template>
      <p v-else-if="busy" class="flex items-center gap-2 p-4 text-muted"><UiSpinner />{{ t("query.running") }}</p>
      <UiEmpty v-else small :title="t('query.emptyTitle')" :body="t('query.emptyBody', { run: displayCombo('Mod+Enter') })" />
    </div>
    <EditPreviewDialog v-if="reviewing && sessionId && active?.editable" :session-id="sessionId" :connection="connection" :table="active.editable.table" :edits="rowEdits" @close="reviewing = false" @applied="applied" />
    <ExportDialog v-if="exporting && sessionId" :driver="connection.driver" v-bind="exporting" :session-id="sessionId" @close="exporting = null" />
  </div>
</template>
