<script setup lang="ts">
import { ArrowRight, ExternalLink, RefreshCw, Star } from "@lucide/vue";
import { computed, onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import ErrorList from "@/components/observe/ErrorList.vue";
import HostLink from "@/components/observe/explore/HostLink.vue";
import Investigation from "@/components/observe/explore/Investigation.vue";
import LogList from "@/components/observe/LogList.vue";
import SeriesChart from "@/components/observe/SeriesChart.vue";
import TraceList from "@/components/observe/TraceList.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { QueryResult } from "@/ipc/bindings/QueryResult";
import type { ServiceOverview } from "@/ipc/bindings/ServiceOverview";
import type { TimeRange } from "@/ipc/bindings/TimeRange";
import { observeOverview, observeQuery } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import type { PaneSpec } from "@/lib/layout";
import { around, DEFAULT_MINUTES, findLink, sizeOf, webUrl } from "@/lib/observe/explore";
import { linkService, openExplore } from "@/lib/observe/explore-links";
import { capabilitiesFor, loadCapabilities, openWeb, useOperation } from "@/lib/observe/explore-query";
import { newQuery } from "@/lib/observe/parse";
import { periodOptions } from "@/lib/observe/period-options";
import { rangeOf } from "@/lib/observe/refresh";
import { sourceName, sourceTitle } from "@/lib/observe/sources";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "service" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const entities = useEntities();
const tabs = useTabs();
const ui = useUi();
const { source, service, name, environment } = props.pane;
const LISTS = ["errors", "logs", "traces"] as const;
const RECENT = 50;
const root = ref<InstanceType<typeof Investigation> | null>(null);
const minutes = ref(DEFAULT_MINUTES);
const range = shallowRef<TimeRange>(rangeOf(minutes.value));
const setup = ref<AppError | null>(null);
const known = computed(() => sourceName(source) !== null);
const capabilities = computed(() => capabilitiesFor(source));
/** Period of the numbers on the screen. */
const overview = useOperation<{ found: ServiceOverview; range: TimeRange }>();
const recent = { errors: useOperation<QueryResult>(), logs: useOperation<QueryResult>(), traces: useOperation<QueryResult>() };
const sections = computed(() => LISTS.filter((s) => capabilities.value?.signals.includes(s)));
const busy = computed(() => overview.busy.value || LISTS.some((s) => recent[s].busy.value));
const link = computed(() => findLink(entities.lists.serviceLink, source, service, environment));

const readOverview = () => overview.run(async (opId) => ({ found: await observeOverview(source, service, range.value, 200, opId), range: range.value }));
function readList(signal: (typeof LISTS)[number]) {
  const query = newQuery(signal);
  return recent[signal].run((opId) => observeQuery({ source, query: { ...query, filters: { ...query.filters, service, environment } }, range: range.value, maxPoints: 1, limit: RECENT }, true, opId));
}
async function load() {
  setup.value = null;
  if (!known.value) return;
  try {
    await loadCapabilities();
  } catch (e) {
    setup.value = toAppError(e);
    return;
  }
  range.value = rangeOf(minutes.value);
  if (capabilities.value?.services) void readOverview();
  for (const s of sections.value) void readList(s);
}
onMounted(() => void load());
const off = tabs.register(props.leafId, { snapshot: () => props.pane });
onBeforeUnmount(off);

const periods = periodOptions(minutes);
function setPeriod(value: string) {
  minutes.value = Number(value);
  void load();
}
const charts = computed(() => (["latency", "throughput", "errorRate"] as const).map((key) => ({ key, series: overview.data.value?.found[key] ?? [] })));
const url = computed(() => webUrl(overview.data.value?.found.url));
const favorite = computed(() => link.value?.favorite ?? false);
const toggleFavorite = () => source.type === "source" && void linkService(source.sourceId, service, environment, { favorite: !favorite.value, name }).catch(ui.fail);
const seeAll = (signal: (typeof LISTS)[number]) => openExplore(source, signal, { service, environment }, minutes.value);
const logs = computed(() => (recent.logs.data.value?.type === "logs" ? recent.logs.data.value.lines : []));
const errors = computed(() => (recent.errors.data.value?.type === "errors" ? recent.errors.data.value.groups : []));
const traces = computed(() => (recent.traces.data.value?.type === "traces" ? recent.traces.data.value.traces : []));
function traceOfLog(id: string) {
  const at = logs.value.find((l) => l.traceId === id)?.atMs ?? range.value.toMs;
  root.value?.openTrace(source, id, around(at, at, 30), service);
}
</script>
<template>
  <Investigation ref="root" :title="name">
    <UiEmpty v-if="!known" class="pt-16" :title="t('observe.source.missing')" :body="t('observe.explore.missingBody')" />
    <UiError v-else-if="setup" :error="setup" :on-retry="load" />
    <div v-else class="@container h-full overflow-y-auto">
      <div class="px-4 pb-8 pt-3">
        <header class="mb-3 flex flex-wrap items-center gap-2">
          <h1 class="selectable min-w-0 truncate text-lg font-semibold">{{ name }}</h1>
          <span v-if="environment" class="text-muted">{{ environment }}</span>
          <button v-if="source.type === 'source'" type="button" class="icon-btn" :class="favorite && 'text-accent!'" :aria-label="t(favorite ? 'common.unfavorite' : 'common.favorite')" :title="t(favorite ? 'common.unfavorite' : 'common.favorite')" @click="toggleFavorite"><Star :size="15" :fill="favorite ? 'currentColor' : 'none'" aria-hidden="true" /></button>
          <span class="flex-1" />
          <button v-if="url" type="button" class="btn" @click="openWeb(url)"><ExternalLink :size="14" aria-hidden="true" />{{ t("observe.explore.openIn", { name: sourceTitle(source) }) }}</button>
          <UiSelect class="w-36!" :model-value="String(minutes)" :options="periods" :label="t('observe.explore.periodLabel')" @update:model-value="setPeriod" />
          <button type="button" class="btn" :disabled="busy" @click="load"><UiSpinner v-if="busy" :size="13" /><RefreshCw v-else :size="13" aria-hidden="true" />{{ t("observe.explore.refresh") }}</button>
        </header>
        <HostLink v-if="source.type === 'source'" class="mb-4" :source="source" :service="service" :name="name" :environment="environment" />

        <UiError v-if="overview.error.value" class="mb-4" :error="overview.error.value" inline :on-retry="readOverview" />
        <div v-if="capabilities?.services && (overview.data.value || overview.busy.value)" class="mb-5 grid gap-x-6 gap-y-4 @3xl:grid-cols-3" :class="overview.busy.value && overview.data.value && 'opacity-60'">
          <section v-for="c in charts" :key="c.key" class="min-w-0">
            <h2 class="mb-1 font-semibold">{{ t(`observe.explore.overview.${c.key}`) }}</h2>
            <div class="h-44">
              <SeriesChart v-if="c.series.length && overview.data.value" :series="c.series" :range="overview.data.value.range" :label="t('observe.explore.overview.label', { measure: t(`observe.explore.overview.${c.key}`), name })" />
              <p v-else class="pt-4 text-muted">{{ t(overview.data.value ? "observe.explore.nothingPeriod" : "common.loading") }}</p>
            </div>
          </section>
        </div>

        <section v-for="s in sections" :key="s" class="mb-5">
          <div class="flex items-center gap-2 border-b border-line pb-1">
            <h2 class="flex-1 font-semibold">{{ t(`observe.explore.recent.${s}`) }}</h2>
            <button type="button" class="btn btn-quiet h-6! px-2! text-xs" :aria-label="t(`observe.explore.seeAll.${s}`)" @click="seeAll(s)">{{ t("observe.explore.inExplore") }}<ArrowRight :size="13" aria-hidden="true" /></button>
          </div>
          <UiError v-if="recent[s].error.value" class="mt-2" :error="recent[s].error.value!" inline :on-retry="() => readList(s)" />
          <p v-else-if="!recent[s].data.value" class="px-3 py-3 text-muted">{{ t("common.loading") }}</p>
          <p v-else-if="!sizeOf(recent[s].data.value!)" class="px-3 py-3 text-muted">{{ t(`observe.explore.nothing.${s}`) }}</p>
          <div v-else :style="{ height: `${s === 'logs' ? 232 : Math.min(sizeOf(recent[s].data.value!) * (s === 'errors' ? 46 : 30) + 1, 232)}px` }">
            <ErrorList v-if="s === 'errors'" :groups="errors" @open="root?.openError(source, $event, range)" />
            <LogList v-else-if="s === 'logs'" :lines="logs" @trace="traceOfLog" />
            <TraceList v-else :traces="traces" @open="root?.openTrace(source, $event.traceId, around($event.startMs, $event.startMs + $event.durationMs, 30), $event.service ?? '')" />
          </div>
        </section>
      </div>
    </div>
  </Investigation>
</template>
