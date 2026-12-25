<script setup lang="ts">
import { Braces, ChartLine, LayoutDashboard, Play, SearchX, Square, X } from "@lucide/vue";
import { computed, onBeforeUnmount, onMounted, reactive, ref, shallowRef, useId, watch } from "vue";
import { useI18n } from "vue-i18n";
import DataSourceSelect from "@/components/observe/explore/DataSourceSelect.vue";
import Investigation from "@/components/observe/explore/Investigation.vue";
import ResultView from "@/components/observe/explore/ResultView.vue";
import SourceSelect from "@/components/observe/explore/SourceSelect.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { ObserveQuery } from "@/ipc/bindings/ObserveQuery";
import type { QueryResult } from "@/ipc/bindings/QueryResult";
import type { Signal } from "@/ipc/bindings/Signal";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { TimeRange } from "@/ipc/bindings/TimeRange";
import { observeQuery } from "@/ipc/commands";
import { displayCombo } from "@/lib/combo";
import { presetName } from "@/lib/observe/dashboards";
import { toAppError } from "@/lib/errors";
import { formatNumber } from "@/lib/format";
import type { PaneSpec } from "@/lib/layout";
import { around, DEFAULT_MINUTES, findLink, LIMITS, missingIn, sizeOf, toDraft, toQuery, widgetKinds } from "@/lib/observe/explore";
import { allSources, sourcesWith } from "@/lib/observe/explore-links";
import { capabilitiesFor, kindOf, loadCapabilities, needsDataSource, reachable, useCatalog, useOperation } from "@/lib/observe/explore-query";
import { shortMoment } from "@/lib/observe/explore-rows";
import { newQuery, SIGNALS } from "@/lib/observe/parse";
import { periodLabel, periodOptions } from "@/lib/observe/period-options";
import { rangeOf } from "@/lib/observe/refresh";
import { sameSource, sourceName, sourceTitle } from "@/lib/observe/sources";
import { newWidget } from "@/lib/observe/widgets";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

type Pane = Extract<PaneSpec, { kind: "explore" }>;
const props = defineProps<{ leafId: string; pane: Pane; visible: boolean; active: boolean }>();
const { t } = useI18n();
const tabs = useTabs();
const entities = useEntities();
const uid = useId();
const investigation = ref<InstanceType<typeof Investigation> | null>(null);
const bar = ref<HTMLFormElement | null>(null);

const source = shallowRef<SourceRef | null>(props.pane.source);
const minutes = ref(props.pane.minutes ?? DEFAULT_MINUTES);
const draft = reactive(toDraft(props.pane.query ?? newQuery("logs")));
const known = computed(() => sourceName(source.value) !== null);
const setup = ref<AppError | null>(null);
const capabilities = computed(() => (known.value ? capabilitiesFor(source.value) : null));
const signals = computed(() => SIGNALS.filter((s) => capabilities.value?.signals.includes(s)));
const language = computed(() => capabilities.value?.languages[draft.signal] ?? null);
const grafana = computed(() => needsDataSource(source.value));
const query = computed(() => toQuery({ ...draft, advanced: advanced.value }));
/** With the filters out of sight, an empty expression must not fall back to them. */
const missing = computed(() => (advanced.value && !draft.expression.trim() ? "expression" : kindOf(source.value) === "httpJson" ? null : missingIn(query.value, grafana.value)));

const periods = periodOptions(minutes);

// Answers: one per signal, so that changing tabs does not lose what was already read.
interface Answer {
  result: QueryResult;
  query: ObserveQuery;
  range: TimeRange;
  minutes: number;
  at: number;
}
const answers = shallowRef<Partial<Record<Signal, Answer>>>({});
const { data: latest, error, busy, run: operate, cancel, reset } = useOperation<Answer>();
const answer = computed(() => answers.value[draft.signal] ?? null);
const size = computed(() => (answer.value ? sizeOf(answer.value.result) : 0));
const outdated = computed(() => answer.value !== null && (answer.value.minutes !== minutes.value || JSON.stringify(answer.value.query) !== JSON.stringify(query.value)));

/** Plain objects: the pane is cloned when it is duplicated. */
const snapshot = (): Pane => ({ kind: "explore", source: source.value, query: JSON.parse(JSON.stringify(query.value)) as ObserveQuery, minutes: minutes.value });
const keep = () => tabs.setPane(props.leafId, snapshot());

async function run() {
  const from = source.value;
  if (!from || !capabilities.value || missing.value) return;
  keep();
  const asked = { query: snapshot().query!, range: rangeOf(minutes.value), minutes: minutes.value };
  const { signal, filters } = asked.query;
  if (signal === "traces" && filters.traceId) return investigation.value?.openTrace(from, filters.traceId, asked.range, filters.service);
  const shown = await operate(async (opId) => {
    const result = await observeQuery({ source: from, query: asked.query, range: asked.range, maxPoints: 300, limit: LIMITS[signal] }, true, opId);
    return { result, ...asked, at: Date.now() };
  });
  if (shown) answers.value = { ...answers.value, [signal]: latest.value! };
}
/** The first question of the pane goes out by itself; from then on, only when asked. */
let started = false;
function start() {
  if (started || !capabilities.value || missing.value) return;
  started = true;
  void run();
}
function choose(signal: Signal) {
  if (signal === draft.signal) return;
  // What was running, or failed, belongs to the other signal.
  cancel();
  error.value = null;
  draft.signal = signal;
}

// Suggestions, read once per source.
const catalog = useCatalog();
const { services, environments, presets } = catalog;
const askPresets = () => draft.signal === "metrics" && source.value && capabilities.value && void catalog.load("presets", source.value);
const suggest = (kind: "services" | "environments") => source.value && reachable(source.value) && void catalog.load(kind, source.value);
const metricPresets = computed(() => presets.value.filter((p) => !p.signal || p.signal === "metrics"));

/** Metrics have no filter that says what to read: it is a ready-made query or an expression. */
const advanced = computed(() => language.value !== null && (draft.advanced || (draft.signal === "metrics" && !metricPresets.value.length)));

function settle() {
  if (capabilities.value && !signals.value.includes(draft.signal)) draft.signal = (["errors", "logs", "traces", "metrics", "alerts"] as const).find((s) => signals.value.includes(s)) ?? "logs";
}
watch(source, (now, old) => {
  if (sameSource(now, old)) return;
  reset();
  catalog.clear();
  answers.value = {};
  investigation.value?.reset();
  Object.assign(draft, { dataSource: "", preset: "", expression: "", advanced: false });
  settle();
  keep();
  start();
});
watch(() => [draft.signal, source.value, capabilities.value], askPresets);

async function prepare() {
  setup.value = null;
  try {
    await loadCapabilities();
    settle();
    start();
  } catch (e) {
    setup.value = toAppError(e);
  }
}
const ui = useUi();
/** The dialog asks for the dashboard and shows a preview. */
function saveWidget() {
  if (!source.value) return;
  const { signal, filters } = query.value;
  ui.open("observeWidget", {
    value: {
      ...newWidget(),
      title: `${t(`observe.explore.signal.${signal}`)}: ${filters.service || filters.text || sourceTitle(source.value)}`,
      kind: widgetKinds(signal, answer.value && !outdated.value ? answer.value.result.type : null)[0],
      source: source.value,
      query: snapshot().query!,
      hostId: source.value.type === "host" ? null : (findLink(entities.lists.serviceLink, source.value, filters.service, filters.environment)?.hostId ?? null),
    },
    minutes: minutes.value,
  });
}
const textField = () => bar.value?.querySelector<HTMLElement>("[data-main]") ?? bar.value?.querySelector<HTMLElement>("[role=combobox]");
const off = tabs.register(props.leafId, {
  snapshot,
  find: () => textField()?.focus(),
  focus: () => {
    if (!investigation.value?.$el?.contains(document.activeElement)) (known.value ? textField() : bar.value?.querySelector<HTMLElement>("[role=combobox]"))?.focus();
  },
});
onMounted(() => void prepare());
onBeforeUnmount(off);

const openTrace = (id: string, from: number, to: number, service: string | null) => source.value && investigation.value?.openTrace(source.value, id, around(from, to, 30), service ?? "");
/** Without a source yet, only those that can answer this. */
const offered = computed(() => sourcesWith(draft.signal));
const noFilters = computed(() => !Object.values(draft.filters).some(Boolean));
</script>
<template>
  <Investigation ref="investigation" :title="t(`observe.explore.signal.${draft.signal}`)">
    <div class="flex h-full flex-col">
      <form ref="bar" class="@container shrink-0 border-b border-line px-3 py-2" @submit.prevent="run">
        <div class="flex flex-wrap items-center gap-2">
          <SourceSelect v-model="source" class="max-w-56 min-w-32 flex-1" :sources="allSources()" />
          <DataSourceSelect v-if="grafana && draft.signal !== 'alerts'" v-model="draft.dataSource" :source="source!" :signal="draft.signal" @ready="start" />
          <div v-if="signals.length" class="order-last flex overflow-x-auto rounded-md border border-line p-px @2xl:order-none" role="group" :aria-label="t('observe.explore.signals')">
            <button v-for="s in signals" :key="s" type="button" class="h-6 rounded-sm px-2.5 hover:bg-hover aria-pressed:bg-accent-soft aria-pressed:font-medium" :class="s !== draft.signal && 'text-muted'" :aria-pressed="s === draft.signal" @click="choose(s)">{{ t(`observe.explore.signal.${s}`) }}</button>
          </div>
          <span class="hidden flex-1 @2xl:block" />
          <UiSelect class="w-36!" :model-value="String(minutes)" :options="periods" :label="t('observe.explore.periodLabel')" @update:model-value="minutes = Number($event)" />
          <button v-if="busy" type="button" class="btn" @click="cancel"><Square :size="12" aria-hidden="true" />{{ t("common.cancel") }}</button>
          <button type="submit" class="btn btn-primary" :disabled="!capabilities || !!missing" :title="t('observe.explore.runHint')"><UiSpinner v-if="busy" :size="13" /><Play v-else :size="13" aria-hidden="true" />{{ t("observe.explore.run") }}</button>
        </div>
        <div v-if="capabilities" class="mt-2 flex flex-wrap items-start gap-2">
          <template v-if="advanced">
            <textarea
              v-model="draft.expression"
              data-main
              rows="3"
              class="field min-w-60 flex-1 font-mono text-xs"
              spellcheck="false"
              autocapitalize="off"
              :aria-label="t('observe.explore.expression', { language })"
              :placeholder="t('observe.explore.expressionHint', { language, combo: displayCombo('Mod+Enter') })"
              @keydown.ctrl.enter.prevent="run"
              @keydown.meta.enter.prevent="run"
            />
          </template>
          <template v-else>
            <UiSelect v-if="draft.signal === 'metrics' && metricPresets.length" v-model="draft.preset" class="w-56!" :options="metricPresets.map((p) => ({ value: p.id, label: presetName(p.id, p.name) }))" :label="t('observe.explore.preset')" :placeholder="t('observe.explore.preset')" />
            <span v-if="draft.filters.traceId" class="inline-flex h-7 max-w-64 items-center gap-1 rounded-md border border-line pl-2 text-xs">
              <span class="truncate">{{ t("observe.explore.trace") }} <span class="font-mono">{{ draft.filters.traceId }}</span></span>
              <IconButton class="size-6!" :icon="X" :size="12" :label="t('observe.explore.removeTrace')" @click="draft.filters.traceId = ''" />
            </span>
            <input v-model="draft.filters.text" data-main type="text" class="field min-w-40 flex-[2]" spellcheck="false" :aria-label="t('observe.explore.text')" :placeholder="t('observe.explore.text')" />
            <input v-model="draft.filters.service" type="text" :list="`${uid}-s`" class="field min-w-36 flex-1" spellcheck="false" :aria-label="t(source?.type === 'host' ? 'observe.explore.hostService' : 'observe.explore.service')" :placeholder="t(source?.type === 'host' ? 'observe.explore.hostService' : 'observe.explore.service')" @focus="suggest('services')" />
            <datalist :id="`${uid}-s`"><option v-for="s in services" :key="s.id" :value="s.id">{{ [s.name !== s.id && s.name, s.detail].filter(Boolean).join(" · ") }}</option></datalist>
            <template v-if="source?.type === 'source'">
              <input v-model="draft.filters.environment" type="text" :list="`${uid}-e`" class="field min-w-28 max-w-44 flex-1" spellcheck="false" :aria-label="t('observe.explore.environment')" :placeholder="t('observe.explore.environment')" @focus="suggest('environments')" />
              <datalist :id="`${uid}-e`"><option v-for="e in environments" :key="e.id" :value="e.id">{{ e.name !== e.id ? e.name : "" }}</option></datalist>
            </template>
            <UiCheck v-if="draft.signal === 'logs' || draft.signal === 'traces'" v-model="draft.filters.onlyErrors" class="h-7" :label="t('observe.explore.onlyErrors')" />
          </template>
          <button v-if="language && !(draft.signal === 'metrics' && !metricPresets.length)" type="button" class="btn aria-pressed:bg-accent-soft" :aria-pressed="advanced" :title="t('observe.explore.advancedHint')" @click="draft.advanced = !draft.advanced"><Braces :size="13" aria-hidden="true" />{{ language === "Grafana" ? t("observe.explore.ownLanguage") : language }}</button>
        </div>
      </form>

      <div v-if="answer" class="flex min-h-8 shrink-0 flex-wrap items-center gap-x-3 border-b border-line px-3 text-xs text-muted" role="status">
        <span class="font-medium tabular-nums text-text">{{ t(`observe.explore.count.${answer.result.type}`, { n: formatNumber(size) }, size) }}</span>
        <span>{{ t("observe.explore.readAt", { when: shortMoment(answer.at), period: periodLabel(answer.minutes) }) }}</span>
        <span v-if="size >= LIMITS[draft.signal] && answer.result.type !== 'series'">{{ t("observe.explore.limited") }}</span>
        <span v-if="outdated && !busy" class="font-medium text-text">{{ t("observe.explore.outdated") }}</span>
        <span class="flex-1" />
        <button type="button" class="btn btn-quiet h-6! px-2! text-xs" :disabled="!!missing" @click="saveWidget"><LayoutDashboard :size="13" aria-hidden="true" />{{ t("observe.explore.saveWidget") }}</button>
      </div>
      <UiError v-if="setup" :error="setup" :on-retry="prepare" />
      <UiError v-else-if="error" class="m-3" :error="error" inline :on-retry="run" />

      <div v-if="!setup" class="min-h-0 flex-1" :class="busy && answer && 'opacity-60'">
        <UiEmpty v-if="source && !known" :icon="SearchX" :title="t('observe.source.missing')" :body="t('observe.explore.missingBody')" />
        <template v-else-if="!source">
          <UiEmpty v-if="offered.length" :icon="ChartLine" :title="draft.filters.text ? t('observe.explore.whereText', { text: draft.filters.text }) : t('observe.explore.chooseSource')" :body="t('observe.explore.chooseBody')">
            <button v-for="s in offered.slice(0, 12)" :key="JSON.stringify(s)" type="button" class="btn" @click="source = s">{{ sourceName(s) }}</button>
          </UiEmpty>
          <UiEmpty v-else :icon="ChartLine" :title="t('observe.explore.noSources')" :body="t('observe.explore.noSourcesBody')">
            <button type="button" class="btn btn-primary" @click="tabs.openSingleton('dashboards')">{{ t("observe.explore.goSources") }}</button>
          </UiEmpty>
        </template>
        <UiEmpty v-else-if="answer && !size" :icon="SearchX" :title="t(`observe.explore.nothing.${draft.signal}`)" :body="t(noFilters || answer.query.expression ? 'observe.explore.nothingPeriod' : 'observe.explore.nothingFilters')" />
        <ResultView
          v-else-if="answer"
          :key="answer.result.type"
          :result="answer.result"
          :range="answer.range"
          @error="investigation?.openError(source, $event, answer.range)"
          @trace="openTrace($event.traceId, $event.startMs, $event.startMs + $event.durationMs, $event.service)"
          @trace-id="(id, at) => openTrace(id, at, at, null)"
        />
        <p v-else-if="busy" class="flex items-center gap-2 px-4 py-6 text-muted" role="status"><UiSpinner />{{ t("observe.explore.asking", { name: sourceName(source) }) }}</p>
        <UiEmpty v-else-if="capabilities && !error" :icon="ChartLine" :title="t(missing ? `observe.explore.missing.${missing}` : 'observe.explore.ready')" :body="t(missing ? 'observe.explore.missingHint' : 'observe.explore.readyBody')">
          <button v-if="!missing" type="button" class="btn" @click="run"><Play :size="13" aria-hidden="true" />{{ t("observe.explore.run") }}</button>
        </UiEmpty>
      </div>
    </div>
  </Investigation>
</template>
