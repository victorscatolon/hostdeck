<script setup lang="ts">
import { ClockAlert, Link2, Play, ScrollText } from "@lucide/vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import LogList from "@/components/observe/LogList.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { LogLine } from "@/ipc/bindings/LogLine";
import type { QueryFilters } from "@/ipc/bindings/QueryFilters";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { TimeRange } from "@/ipc/bindings/TimeRange";
import { observeQuery } from "@/ipc/commands";
import { isCode } from "@/lib/errors";
import { formatNumber } from "@/lib/format";
import { around, isExact, LIMITS } from "@/lib/observe/explore";
import { sourcesWith } from "@/lib/observe/explore-links";
import { needsDataSource, useOperation } from "@/lib/observe/explore-query";
import { fullMoment } from "@/lib/observe/explore-rows";
import { newQuery } from "@/lib/observe/parse";
import { sameSource, sourceTitle } from "@/lib/observe/sources";
import DataSourceSelect from "./DataSourceSelect.vue";
import HostLink from "./HostLink.vue";
import SourceSelect from "./SourceSelect.vue";
import type { Step } from "./steps";

const props = defineProps<{ source: SourceRef; traceId: string | null; service: string; fromMs: number; toMs: number }>();
const emit = defineEmits<{ go: [step: Step] }>();
const { t } = useI18n();
const able = computed(() => sourcesWith("logs"));
const chosen = ref<SourceRef | null>(able.value.find((s) => sameSource(s, props.source)) ?? null);
const dataSource = ref("");
/** Services are often named differently in another source. */
const service = ref(props.service);
const minutes = ref("5");
const windows = computed(() => ["1", "5", "15", "60"].map((v) => ({ value: v, label: t("observe.explore.window", { n: v }, Number(v)) })));
interface Found {
  lines: LogLine[];
  exact: boolean;
  source: SourceRef;
  service: string;
  minutes: number;
}
const { data, error, busy, run, reset } = useOperation<Found>();
const waiting = computed(() => needsDataSource(chosen.value) && !dataSource.value);

function load() {
  const source = chosen.value;
  if (!source || waiting.value) return;
  const wide = Number(minutes.value);
  const wanted = service.value.trim();
  const ask = async (filters: Partial<QueryFilters>, range: TimeRange, opId: string) => {
    const query = newQuery("logs");
    const result = await observeQuery({ source, query: { ...query, dataSource: dataSource.value, filters: { ...query.filters, ...filters } }, range, maxPoints: 300, limit: LIMITS.logs }, true, opId);
    return result.type === "logs" ? result.lines : [];
  };
  const id = props.traceId;
  void run(async (opId, alive) => {
    // The commands of a host do not know about traces.
    if (id && source.type === "source") {
      try {
        const lines = await ask({ traceId: id }, around(props.fromMs, props.toMs, 60), opId);
        if (isExact(lines, id)) return { lines, exact: true, source, service: wanted, minutes: wide };
      } catch (e) {
        if (!isCode(e, "unsupported") && !isCode(e, "invalidInput")) throw e;
      }
      if (!alive()) return { lines: [], exact: false, source, service: wanted, minutes: wide };
    }
    return { lines: await ask({ service: wanted }, around(props.fromMs, props.toMs, wide), opId), exact: false, source, service: wanted, minutes: wide };
  });
}
watch(chosen, (now, old) => {
  if (sameSource(now, old)) return;
  dataSource.value = "";
  reset();
  load();
});
load();
</script>
<template>
  <div class="flex h-full flex-col">
    <header class="shrink-0 border-b border-line px-4 py-2.5">
      <div class="flex flex-wrap items-center gap-2">
        <h2 class="text-base font-semibold">{{ t(traceId ? "observe.explore.traceLogs" : "observe.explore.nearLogs") }}</h2>
        <SourceSelect v-model="chosen" class="w-56!" :sources="able" />
        <DataSourceSelect v-if="chosen && needsDataSource(chosen)" v-model="dataSource" :source="chosen" signal="logs" @ready="load" />
        <button v-if="chosen && needsDataSource(chosen)" type="button" class="btn" :disabled="waiting" @click="load"><Play :size="13" aria-hidden="true" />{{ t("observe.explore.run") }}</button>
        <span class="flex-1" />
        <HostLink :source="chosen?.type === 'host' ? chosen : source" :service="props.service" />
      </div>
      <p v-if="traceId" class="selectable mt-1 truncate font-mono text-xs text-muted">{{ traceId }}</p>
    </header>
    <div v-if="data" class="shrink-0 border-b border-line px-4 py-2" role="status">
      <p v-if="data.exact" class="flex items-center gap-2 text-muted"><Link2 :size="14" class="shrink-0" aria-hidden="true" />{{ t("observe.explore.exact", { n: formatNumber(data.lines.length) }, data.lines.length) }}</p>
      <template v-else>
        <p class="flex items-start gap-2">
          <ClockAlert :size="14" class="mt-0.5 shrink-0" aria-hidden="true" />
          <span><strong class="font-semibold">{{ t("observe.explore.approximate") }}</strong> {{ t(traceId ? "observe.explore.approximateBody" : "observe.explore.approximateNoTrace", { source: sourceTitle(data.source), when: fullMoment(fromMs) }) }}</span>
        </p>
        <form class="mt-2 flex flex-wrap items-center gap-2" @submit.prevent="load">
          <input v-model="service" type="text" class="field w-52! font-mono text-xs" spellcheck="false" :aria-label="t('observe.explore.service')" :placeholder="t('observe.explore.anyService')" />
          <UiSelect v-model="minutes" class="w-52!" :options="windows" :label="t('observe.explore.windowLabel')" />
          <button type="submit" class="btn"><Play :size="13" aria-hidden="true" />{{ t("observe.explore.run") }}</button>
          <span class="text-xs text-muted">{{ t("observe.explore.count.logs", { n: formatNumber(data.lines.length) }, data.lines.length) }}</span>
        </form>
      </template>
    </div>
    <UiError v-if="error" class="m-3" :error="error" inline :on-retry="load" />
    <p v-else-if="busy && !data" class="flex items-center gap-2 px-4 py-6 text-muted" role="status"><UiSpinner />{{ t("observe.explore.loadingLogs") }}</p>
    <UiEmpty v-else-if="!chosen" :icon="ScrollText" :title="t('observe.explore.chooseLogs')" :body="t('observe.explore.chooseLogsBody', { name: sourceTitle(source) })" />
    <UiEmpty v-else-if="data && !data.lines.length" :icon="ScrollText" :title="t('observe.explore.noLogs')" :body="t('observe.explore.noLogsBody')" />
    <LogList v-if="data?.lines.length" class="min-h-0 flex-1" :class="busy && 'opacity-60'" :lines="data.lines" @trace="(id) => id !== traceId && emit('go', { type: 'trace', source: data!.source, traceId: id, range: around(fromMs, toMs, 60), service })" />
  </div>
</template>
