<script setup lang="ts">
import { PanelLeft, Plus, Trash2, X } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import CsvImportDialog from "@/components/db/CsvImportDialog.vue";
import ExportDialog from "@/components/db/ExportDialog.vue";
import HistoryPanel from "@/components/db/HistoryPanel.vue";
import QueryTab from "@/components/db/QueryTab.vue";
import SchemaTree from "@/components/db/SchemaTree.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { CompletionTable } from "@/ipc/bindings/CompletionTable";
import type { SavedQuery } from "@/ipc/bindings/SavedQuery";
import type { TableRef } from "@/ipc/bindings/TableRef";
import * as ipc from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { compact } from "@/lib/platform";
import type { PaneSpec } from "@/lib/layout";
import { selectAll } from "@/lib/sql";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "database" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const entities = useEntities();
const tabs = useTabs();
const ui = useUi();
const connection = computed(() => entities.dbById.get(props.pane.connectionId));

const sessionId = ref<string | null>(null);
const error = ref<AppError | null>(null);
const opening = ref(false);
const tables = ref<CompletionTable[]>([]);
let gone = false;
async function connect() {
  if (opening.value) return;
  opening.value = true;
  error.value = null;
  try {
    const id = await ipc.dbOpen(props.pane.connectionId);
    if (gone) return void ipc.dbClose(id).catch(() => undefined);
    sessionId.value = id;
    void loadCompletion();
  } catch (e) {
    error.value = toAppError(e);
    if (error.value.code === "hostKeyChanged") keyAlert();
  } finally {
    opening.value = false;
  }
}
async function loadCompletion() {
  if (!sessionId.value) return;
  // Without autocomplete the editor is still useful: the failure does not interrupt.
  tables.value = await ipc.dbCompletion(sessionId.value).catch(() => []);
}
const host = computed(() => (connection.value?.hostId ? entities.hostById.get(connection.value.hostId) : undefined));
function keyAlert() {
  if (host.value && error.value) ui.open("hostKeyChanged", { host: host.value, error: error.value, retry: () => void connect() });
}

interface Query {
  id: number;
  title: string;
  initial: string;
  sql: string;
  savedQueryId: string | null;
  autoRun: boolean;
}
let next = 1;
const make = (title: string, sql: string, savedQueryId: string | null = null, autoRun = false): Query => ({ id: next++, title: title || t("query.untitled", { n: next - 1 }), initial: sql, sql, savedQueryId, autoRun });
const queries = ref<Query[]>(
  props.pane.queries.length ? props.pane.queries.map((q, i) => make(q.title, q.sql, q.savedQueryId, i === 0 && props.pane.autoRun === true)) : [make("", "")],
);
const activeQuery = ref(queries.value[0].id);
const refs = new Map<number, InstanceType<typeof QueryTab>>();
const setRef = (id: number, el: unknown) => (el ? refs.set(id, el as InstanceType<typeof QueryTab>) : refs.delete(id));
async function add(q: Query = make("", "")) {
  queries.value.push(q);
  activeQuery.value = q.id;
  await nextTick();
  refs.get(q.id)?.focus();
}
async function closeQuery(id: number) {
  if (!(await refs.get(id)?.canClose())) return;
  const at = queries.value.findIndex((q) => q.id === id);
  queries.value.splice(at, 1);
  if (!queries.value.length) return add();
  if (activeQuery.value === id) activeQuery.value = queries.value[Math.min(at, queries.value.length - 1)].id;
}
const current = computed(() => queries.value.find((q) => q.id === activeQuery.value));

function openTable(table: TableRef, type: string | null) {
  const c = connection.value;
  if (!c) return;
  // In Redis, the database only needs to be chosen when it is another one.
  const own = c.driver === "redis" && table.schema === `db${c.database || 0}`;
  void add(make(table.name, selectAll(own ? { ...table, schema: null } : table, c.driver, type), null, true));
}
async function openDdl(table: TableRef) {
  if (!sessionId.value) return;
  try {
    await add(make(`${table.name} DDL`, await ipc.dbDdl(sessionId.value, table)));
  } catch (e) {
    ui.fail(e);
  }
}
const exporting = ref<TableRef | null>(null);
const importing = ref<{ table: TableRef; columns: string[] } | null>(null);
async function importCsv(table: TableRef) {
  const find = () => tables.value.find((x) => x.name === table.name && (!x.schema || !table.schema || x.schema === table.schema))?.columns;
  if (!find()) await loadCompletion();
  const columns = find();
  if (columns) importing.value = { table, columns };
  else ui.toast("error", t("csv.noColumns"), t("csv.noColumnsAction"));
}

async function saveQuery(q: Query, sql: string) {
  if (!sql.trim()) return;
  const existing = entities.lists.savedQuery.find((s) => s.id === q.savedQueryId);
  const name = existing?.name ?? (await ui.prompt({ title: t("query.save"), label: t("common.name"), value: q.title }));
  if (!name) return;
  try {
    const saved = await entities.save("savedQuery", { id: existing?.id ?? "", name, sql, connectionId: props.pane.connectionId, tags: existing?.tags ?? [] });
    q.savedQueryId = saved.id;
    q.title = saved.name;
    ui.ok(t("query.saved", { name }));
  } catch (e) {
    ui.fail(e);
  }
}
const savedQueries = computed(() => entities.lists.savedQuery.filter((s) => s.connectionId === props.pane.connectionId || s.connectionId === null));
function openSaved(s: SavedQuery) {
  const open = queries.value.find((q) => q.savedQueryId === s.id);
  if (open) activeQuery.value = open.id;
  else void add(make(s.name, s.sql, s.id));
}
async function deleteSaved(s: SavedQuery) {
  if (!(await ui.confirm({ title: t("query.deleteTitle", { name: s.name }), body: t("common.cannotUndo"), confirmLabel: t("common.delete"), danger: true }))) return;
  await entities.remove("savedQuery", s.id);
  for (const q of queries.value) if (q.savedQueryId === s.id) q.savedQueryId = null;
}

type Side = "tree" | "saved" | "history";
const side = ref<Side>("tree");
const sideOpen = ref(!compact.value);
/** Over the query, it leaves when something is opened from it. */
watch(() => activeQuery.value, () => compact.value && (sideOpen.value = false));
const sideWidth = ref(236);
const historyStamp = ref(0);
function resize(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement;
  const from = e.clientX - sideWidth.value;
  el.setPointerCapture(e.pointerId);
  const move = (m: PointerEvent) => (sideWidth.value = Math.min(480, Math.max(170, m.clientX - from)));
  el.addEventListener("pointermove", move);
  el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
}

const off = tabs.register(props.leafId, {
  focus: () => refs.get(activeQuery.value)?.focus(),
  find: () => refs.get(activeQuery.value)?.find(),
  snapshot: () => ({ kind: "database", connectionId: props.pane.connectionId, queries: queries.value.map((q) => ({ title: q.title, sql: q.sql, savedQueryId: q.savedQueryId })) }),
  canClose: async () => {
    for (const r of refs.values()) if (!(await r.canClose())) return false;
    return true;
  },
});
onMounted(connect);
onBeforeUnmount(() => {
  gone = true;
  off();
  if (sessionId.value) void ipc.dbClose(sessionId.value).catch(() => undefined);
});
</script>
<template>
  <UiEmpty v-if="!connection" :title="t('db.missing')" :body="t('db.missingBody')" />
  <p v-else-if="opening" class="flex items-center gap-2 p-5 text-muted"><UiSpinner />{{ t(host ? "db.openingVia" : "db.opening", { name: connection.name, host: host?.name ?? "" }) }}</p>
  <UiError v-else-if="error" :error="error" @retry="connect">
    <button v-if="error.code === 'hostKeyChanged'" type="button" class="btn" @click="keyAlert">{{ t("hostKey.review") }}</button>
    <button type="button" class="btn" @click="ui.open('database', { value: connection })">{{ t("db.edit") }}</button>
  </UiError>
  <div v-else-if="sessionId" class="relative flex h-full">
    <div v-if="compact && sideOpen" class="absolute inset-0 z-20 bg-scrim" @click="sideOpen = false" />
    <Teleport defer :to="`#pane-tools-${leafId}`"><IconButton :icon="PanelLeft" :size="14" :label="t('db.toggleSide')" :aria-expanded="sideOpen" @click="sideOpen = !sideOpen" /></Teleport>
    <aside v-show="sideOpen" class="flex shrink-0 flex-col border-r border-line bg-panel" :class="compact ? 'absolute inset-y-0 left-0 z-20 min-w-[80%] max-w-[90%] shadow-pop' : 'relative max-w-[60%]'" :style="{ width: `${sideWidth}px` }" :aria-label="t('tree.label')">
      <div role="tablist" class="flex h-[34px] shrink-0 items-center gap-0.5 border-b border-line px-1.5">
        <button v-for="s in (['tree', 'saved', 'history'] as const)" :key="s" type="button" role="tab" :aria-selected="side === s" class="h-6 min-w-0 truncate rounded-sm px-2 text-xs text-muted hover:bg-hover aria-selected:bg-accent-soft aria-selected:font-semibold aria-selected:text-text" @click="side = s">{{ t(`db.side.${s}`) }}</button>
      </div>
      <div class="min-h-0 flex-1">
        <SchemaTree v-show="side === 'tree'" :session-id="sessionId" :driver="connection.driver" :read-only="connection.readOnly" @open-table="openTable" @ddl="openDdl" @export="exporting = $event" @import-csv="importCsv" @refresh="loadCompletion" />
        <template v-if="side === 'saved'">
          <UiEmpty v-if="!savedQueries.length" small :title="t('query.noneSaved')" :body="t('query.noneSavedBody')" />
          <ul v-else class="h-full overflow-y-auto p-1">
            <li v-for="s in savedQueries" :key="s.id" class="group flex items-center rounded-sm hover:bg-hover"><button type="button" class="min-w-0 flex-1 truncate px-2 py-1 text-left" :title="s.sql" @click="openSaved(s)">{{ s.name }}</button><IconButton class="size-[22px]! opacity-0 focus-visible:opacity-100 group-hover:opacity-100" :icon="Trash2" :size="12" :label="t('common.delete')" @click="deleteSaved(s)" /></li>
          </ul>
        </template>
        <HistoryPanel v-if="side === 'history'" :connection-id="connection.id" :stamp="historyStamp" @use="add(make('', $event))" />
      </div>
      <div class="absolute inset-y-0 -right-[3px] z-10 w-[6px] cursor-col-resize hover:bg-accent/40" @pointerdown.prevent="resize" />
    </aside>
    <div class="flex min-w-0 flex-1 flex-col">
      <div class="flex h-[30px] shrink-0 items-stretch border-b border-line bg-panel">
        <div role="tablist" :aria-label="t('query.tabs')" class="flex min-w-0 overflow-x-auto [scrollbar-width:none]">
          <div v-for="q in queries" :key="q.id" class="group flex shrink-0 items-center border-r border-line pr-1" :class="q.id === activeQuery ? 'bg-bg shadow-[inset_0_2px_0_var(--accent)]' : 'text-muted hover:bg-hover'" @auxclick="$event.button === 1 && closeQuery(q.id)">
            <button type="button" role="tab" :aria-selected="q.id === activeQuery" class="h-full max-w-44 truncate pl-3 pr-1 focus-visible:-outline-offset-2" @click="activeQuery = q.id">{{ q.title }}</button>
            <button type="button" class="icon-btn size-[18px]!" :aria-label="t('tabs.closeNamed', { name: q.title })" @click="closeQuery(q.id)"><X :size="11" aria-hidden="true" /></button>
          </div>
        </div>
        <IconButton class="ml-0.5 self-center" :icon="Plus" :size="14" :label="t('query.new')" @click="add()" />
      </div>
      <div class="relative min-h-0 flex-1">
        <QueryTab v-for="q in queries" v-show="q.id === activeQuery" :key="q.id" :ref="(el) => setRef(q.id, el)" class="absolute inset-0" :connection="connection" :tables="tables" :initial="q.initial" :title="q.title" :auto-run="q.autoRun" :shown="q === current" @change="q.sql = $event" @save="saveQuery(q, $event)" @executed="historyStamp++" />
      </div>
    </div>
    <ExportDialog v-if="exporting" :session-id="sessionId" :driver="connection.driver" :sql="selectAll(exporting, connection.driver)" :name="exporting.name" @close="exporting = null" />
    <CsvImportDialog v-if="importing" :session-id="sessionId" :connection="connection" v-bind="importing" @close="importing = null" />
  </div>
</template>
