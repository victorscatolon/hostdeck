<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import AlertList from "@/components/observe/AlertList.vue";
import ErrorList from "@/components/observe/ErrorList.vue";
import LogList from "@/components/observe/LogList.vue";
import ResultTable from "@/components/observe/ResultTable.vue";
import SeriesChart from "@/components/observe/SeriesChart.vue";
import TraceList from "@/components/observe/TraceList.vue";
import type { ErrorGroup } from "@/ipc/bindings/ErrorGroup";
import type { QueryResult } from "@/ipc/bindings/QueryResult";
import type { TimeRange } from "@/ipc/bindings/TimeRange";
import type { TraceSummary } from "@/ipc/bindings/TraceSummary";

const props = defineProps<{ result: QueryResult; range: TimeRange }>();
const emit = defineEmits<{ error: [group: ErrorGroup]; trace: [trace: TraceSummary]; traceId: [id: string, atMs: number] }>();
const { t } = useI18n();
/** The line the id came from, for the period of the trace. */
const momentOf = computed(() => new Map(props.result.type === "logs" ? props.result.lines.map((l) => [l.traceId, l.atMs]) : []));
</script>
<template>
  <LogList v-if="result.type === 'logs'" :lines="result.lines" @trace="emit('traceId', $event, momentOf.get($event) ?? range.toMs)" />
  <ErrorList v-else-if="result.type === 'errors'" :groups="result.groups" @open="emit('error', $event)" />
  <TraceList v-else-if="result.type === 'traces'" :traces="result.traces" @open="emit('trace', $event)" />
  <AlertList v-else-if="result.type === 'alerts'" :alerts="result.alerts" />
  <div v-else-if="result.type === 'series'" class="h-full max-h-[420px] min-h-48 p-3"><SeriesChart :series="result.series" :range="range" :label="t('observe.explore.signal.metrics')" /></div>
  <ResultTable v-else :columns="result.columns" :rows="result.rows" :truncated="result.truncated" :label="t('observe.explore.signal.metrics')" />
</template>
