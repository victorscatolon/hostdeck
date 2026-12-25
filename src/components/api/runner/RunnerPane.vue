<script setup lang="ts">
import { save } from "@tauri-apps/plugin-dialog";
import { Download } from "@lucide/vue";
import { computed, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import type { MenuItem } from "@/components/ui/types";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import ApiError from "@/components/api/fields/ApiError.vue";
import UiError from "@/components/ui/UiError.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiProgress from "@/components/ui/UiProgress.vue";
import type { ApiReportFormat } from "@/ipc/bindings/ApiReportFormat";
import type { ApiRunEvent } from "@/ipc/bindings/ApiRunEvent";
import type { ApiRunStep } from "@/ipc/bindings/ApiRunStep";
import type { ApiRunSummary } from "@/ipc/bindings/ApiRunSummary";
import type { AppError } from "@/ipc/bindings/AppError";
import { apiRun, apiRunReport, opCancel } from "@/ipc/commands";
import { openRequest } from "@/lib/api/collections/actions";
import { fileName } from "@/lib/api/collections/formats";
import { chosenItems, mergeRows, runRows, totalsOf, type RunRow } from "@/lib/api/collections/run";
import { failApi } from "@/lib/api/errors";
import { toAppError } from "@/lib/errors";
import { formatDuration } from "@/lib/format";
import type { PaneSpec } from "@/lib/layout";
import { useSubmit } from "@/lib/use-form";
import { useApi } from "@/stores/api";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import type { RunForm } from "./form";
import ScriptsDialog from "@/components/api/request/ScriptsDialog.vue";
import RunResults from "./RunResults.vue";
import RunSetup from "./RunSetup.vue";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "apiRun" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const api = useApi();
const tabs = useTabs();
const ui = useUi();
const id = computed(() => props.pane.collectionId);
const collection = computed(() => api.collectionById.get(id.value));

// What to run
const rows = shallowRef<RunRow[]>([]);
const natural = computed(() => runRows(api.treeOf(id.value) ?? { folders: [], requests: [] }, []));
const failure = shallowRef<AppError | null>(null);
const ready = ref(false);
async function read() {
  failure.value = null;
  try {
    await api.ensureTree(id.value);
  } catch (e) {
    failure.value = toAppError(e);
  }
}
watch(() => api.treeOf(id.value), (tree) => {
  if (!tree) return;
  rows.value = ready.value ? mergeRows(rows.value, natural.value) : runRows(tree, props.pane.items);
  ready.value = true;
}, { immediate: true });
watch(collection, (now) => now && void read(), { immediate: true });
const form = ref<RunForm>({ environmentId: api.activeEnvironment(id.value)?.id ?? null, iterations: 1, delayMs: 0, dataPath: null, stopOnFailure: false, keepVariables: false });
// One that was deleted, or that only arrived after the pane, when the session comes back.
let touched = false;
watch(() => form.value.environmentId, () => (touched = true), { flush: "sync" });
watch([() => api.activeEnvironment(id.value)?.id ?? null, () => api.environments], ([active]) => {
  const now = form.value.environmentId;
  if (touched && (now === null || api.environmentById.has(now))) return;
  form.value = { ...form.value, environmentId: active };
  touched = false;
});

// Running
const { busy, error, submit } = useSubmit();
const steps = shallowRef<ApiRunStep[]>([]);
const total = ref(0);
const iterations = ref(1);
const now = ref("");
const summary = shallowRef<ApiRunSummary | null>(null);
const showing = ref(false);
/** Identifies the run, so that events of a previous one do not enter it. */
const run = ref("");
/** Many responses can arrive in a frame: the list is only redrawn once. */
let arrived: ApiRunStep[] = [];
let frame = 0;
function draw() {
  cancelAnimationFrame(frame);
  frame = 0;
  if (arrived.length) steps.value = [...steps.value, ...arrived];
  arrived = [];
}
function heard(e: ApiRunEvent) {
  if (e.type === "started") {
    total.value = e.total;
    iterations.value = e.iterations;
  } else if (e.type === "running") now.value = e.name;
  else if (e.type === "step") {
    arrived.push(e.step);
    frame ||= requestAnimationFrame(draw);
  }
}
/** Scripts that came from outside: without an answer, the run would have no tests and nobody would know why. */
const asking = ref(false);
async function start(asked = false) {
  if (!asked && api.treeOf(id.value)?.scripts === "ask") return void (asking.value = true);
  const chosen = rows.value.filter((r) => r.on);
  if (!chosen.length || !collection.value) return;
  await submit(async () => {
    const mine = (run.value = crypto.randomUUID());
    steps.value = [];
    arrived = [];
    summary.value = null;
    total.value = 0;
    now.value = "";
    showing.value = true;
    const items = chosen.map((r) => ({ id: r.id, folder: false }));
    summary.value = await apiRun({ ...form.value, collectionId: id.value, hostId: api.callHost(id.value), items }, mine, (e) => run.value === mine && heard(e));
    draw();
  });
}
const stop = () => busy.value && void opCancel(run.value).catch(ui.fail);
const totals = computed(() => totalsOf(steps.value));
const blocked = computed(() => steps.value.some((s) => s.result.scriptsBlocked));

async function report(format: ApiReportFormat) {
  if (!summary.value) return;
  const path = await save({ defaultPath: `${fileName(collection.value?.name ?? "")}.${format === "json" ? "json" : "xml"}` });
  if (!path) return;
  try {
    await apiRunReport(summary.value.id, path, format);
    ui.ok(t("api.shell.runner.reportSaved"));
  } catch (e) {
    failApi(e);
  }
}
const reports: MenuItem[] = [
  { label: "JSON", run: () => void report("json") },
  { label: "JUnit XML", run: () => void report("junit") },
];

const root = ref<HTMLElement | null>(null);
const off = tabs.register(props.leafId, {
  snapshot: () => ({ ...props.pane, items: ready.value ? chosenItems(rows.value, natural.value) : props.pane.items }),
  canClose: () => !busy.value || ui.confirm({ title: t("api.shell.runner.closeTitle"), body: t("api.shell.runner.closeBody"), confirmLabel: t("api.shell.runner.cancel"), danger: true }),
  focus: () => root.value?.focus(),
});
onBeforeUnmount(() => {
  off();
  cancelAnimationFrame(frame);
  // Also on locking: nothing is sent without the screen that shows it.
  if (busy.value) void opCancel(run.value).catch(() => undefined);
});
</script>
<template>
  <div ref="root" tabindex="-1" class="flex h-full flex-col outline-none">
    <UiEmpty v-if="api.loaded && !collection" :title="t('api.shell.missing')" />
    <UiError v-else-if="failure" :error="failure" :on-retry="read" />
    <template v-else-if="showing">
      <header class="shrink-0 border-b border-line">
        <div class="flex min-h-10 flex-wrap items-center gap-x-4 gap-y-1 py-1.5 pl-3 pr-2">
          <p role="status" class="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-3 tabular-nums">
            <span v-if="busy" class="truncate font-semibold">{{ now ? t("api.shell.runner.running", { name: now }) : t("conn.connecting") }}</span>
            <span v-else-if="summary?.cancelled" class="font-semibold">{{ t("api.shell.runner.cancelled") }}</span>
            <span class="text-muted">{{ t("api.shell.runner.progress", { done: steps.length, total }) }}</span>
            <span v-if="totals.passed" class="text-muted">{{ t("api.shell.runner.passed", { n: totals.passed }, totals.passed) }}</span>
            <span v-if="totals.failed" class="font-semibold text-danger">{{ t("api.shell.runner.failed", { n: totals.failed }, totals.failed) }}</span>
            <span v-if="totals.errors" class="font-semibold text-danger">{{ t("api.shell.runner.errors", { n: totals.errors }, totals.errors) }}</span>
            <template v-if="summary && summary.requests">
              <span class="text-muted">{{ t("api.shell.runner.total", { time: formatDuration(summary.elapsedMs) }) }}</span>
              <span class="text-muted">{{ t("api.shell.runner.average", { time: formatDuration(summary.averageMs) }) }}</span>
            </template>
          </p>
          <div class="flex shrink-0 gap-1.5">
            <button v-if="busy" type="button" class="btn" @click="stop">{{ t("api.shell.runner.cancel") }}</button>
            <template v-else>
              <UiMenu v-if="summary" :items="reports" align="end"><button type="button" class="btn"><Download :size="14" aria-hidden="true" />{{ t("api.shell.runner.report") }}</button></UiMenu>
              <button type="button" class="btn" @click="showing = false">{{ t("api.shell.runner.back") }}</button>
              <button type="button" class="btn btn-primary" @click="start()">{{ t("api.shell.runner.again") }}</button>
            </template>
          </div>
        </div>
        <UiProgress v-if="busy" class="rounded-none!" :done="steps.length" :total="total || null" :label="t('api.shell.runner.results')" />
      </header>
      <p v-if="blocked" class="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 border-b border-line bg-panel px-3 py-1.5">
        {{ t("api.pane.scripts.blocked") }}<button v-if="!busy" type="button" class="btn btn-quiet h-6! px-2! text-xs" @click="ui.open('apiScripts', { collectionId: id })">{{ t("api.pane.scripts.review") }}</button>
      </p>
      <ApiError v-if="error" class="m-3" :error="error" />
      <RunResults v-if="!error || steps.length" :key="run" :steps="steps" :iterations="iterations" :running="busy" @open="openRequest(id, $event)" />
    </template>
    <RunSetup v-else-if="ready" v-model:rows="rows" v-model:form="form" :collection-id="id" :busy="busy" class="min-h-0 flex-1" @start="start()" />
    <ScriptsDialog v-if="asking" :collection-id="id" @close="asking = false" @answer="start(true)" />
  </div>
</template>
