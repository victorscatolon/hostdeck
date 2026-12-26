<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { ErrorGroup } from "@/ipc/bindings/ErrorGroup";
import type { QueryResult } from "@/ipc/bindings/QueryResult";
import type { TimeRange } from "@/ipc/bindings/TimeRange";
import type { TraceSummary } from "@/ipc/bindings/TraceSummary";
import type { WidgetKind } from "@/ipc/bindings/WidgetKind";
import { displayNames, summarize } from "@/lib/observe/chart";
import { presetUnit } from "@/lib/observe/dashboards";
import { formatValue } from "@/lib/observe/format";
import { tableToSeries, toFigures } from "@/lib/observe/widgets";
import AlertList from "./AlertList.vue";
import ErrorList from "./ErrorList.vue";
import LogList from "./LogList.vue";
import ResultTable from "./ResultTable.vue";
import SeriesChart from "./SeriesChart.vue";
import TraceList from "./TraceList.vue";

/** An answer drawn as the widget asks. `preset` says what a table of Portopus itself measures. */
const props = defineProps<{ kind: WidgetKind; result: QueryResult; range: TimeRange; label: string; preset?: string }>();
defineEmits<{ trace: [traceId: string]; error: [group: ErrorGroup]; openTrace: [trace: TraceSummary] }>();
const { t } = useI18n();
const MAX_FIGURES = 6;
const unit = computed(() => presetUnit(props.preset ?? ""));
const figureText = (value: number, own: typeof unit.value) => (props.preset === "status" && (value === 0 || value === 1) ? t(value ? "observe.dashboard.up" : "observe.dashboard.down") : formatValue(value, own === "none" ? unit.value : own));

const series = computed(() => {
  const { result } = props;
  if (props.kind !== "series") return null;
  if (result.type === "series") return result.series;
  return result.type === "table" ? (tableToSeries(result)?.map((s) => ({ ...s, unit: unit.value })) ?? null) : null;
});
const figures = computed(() => {
  if (props.kind !== "number") return null;
  const names = props.result.type === "series" ? displayNames(props.result.series) : null;
  return toFigures(props.result)?.map((f, i) => ({ name: names?.[i] ?? f.name, text: typeof f.value === "string" ? f.value : f.value === null ? "–" : figureText(f.value, f.unit) })) ?? null;
});
/** Why the address counts as down. */
const reason = computed(() => {
  const down = props.preset === "status" && props.result.type === "series" ? props.result.series[0] : undefined;
  return down && summarize(down).last === 0 ? (down.labels.reason ?? (down.labels.code && `HTTP ${down.labels.code}`)) : undefined;
});
/** Series asked as a table: a line for each. */
const table = computed(() => {
  const { result } = props;
  if (result.type === "table") return props.kind === "number" || series.value ? null : result;
  if (props.kind !== "table" || result.type !== "series") return null;
  const names = displayNames(result.series);
  const columns = (["series", "last", "min", "avg", "max"] as const).map((c) => t(`observe.dashboard.column.${c}`));
  const rows = result.series.map((s, i) => {
    const { last, min, avg, max } = summarize(s);
    return [names[i], ...[last, min, avg, max].map((v) => (v === null ? null : formatValue(v, s.unit)))];
  });
  return { columns, rows, truncated: false };
});
</script>
<template>
  <SeriesChart v-if="series" :series="series" :range="range" :label="label" />
  <div v-else-if="figures" class="@container h-full overflow-auto">
    <p v-if="!figures.length" class="grid h-full place-items-center text-muted">{{ t("observe.dashboard.chart.empty") }}</p>
    <div v-else-if="figures.length === 1" class="selectable flex h-full flex-col justify-center px-2 [overflow-wrap:anywhere]"><p class="text-[26px] font-semibold leading-tight @3xs:text-[30px]">{{ figures[0].text }}</p><p v-if="reason" class="truncate text-xs text-danger" :title="reason">{{ reason }}</p></div>
    <dl v-else class="selectable grid min-h-full grid-cols-[repeat(auto-fit,minmax(84px,1fr))] items-center gap-x-3 gap-y-1 px-2">
      <div v-for="(f, i) in figures.slice(0, MAX_FIGURES)" :key="i" class="flex min-w-0 flex-col-reverse"><dt class="truncate text-xs text-muted" :title="f.name">{{ f.name }}</dt><dd class="truncate text-lg font-semibold">{{ f.text }}</dd></div>
      <p v-if="figures.length > MAX_FIGURES" class="text-xs text-faint">{{ t("observe.dashboard.moreFigures", { n: figures.length - MAX_FIGURES }) }}</p>
    </dl>
  </div>
  <div v-else-if="table" class="flex h-full flex-col">
    <p v-if="kind === 'series'" class="shrink-0 px-2 pb-1 text-xs text-muted">{{ t("observe.dashboard.notSeries") }}</p>
    <ResultTable class="min-h-0 flex-1" :columns="table.columns" :rows="table.rows" :truncated="table.truncated" :label="label" />
  </div>
  <LogList v-else-if="result.type === 'logs' && result.lines.length" :lines="result.lines" @trace="$emit('trace', $event)" />
  <ErrorList v-else-if="result.type === 'errors' && result.groups.length" :groups="result.groups" @open="$emit('error', $event)" />
  <TraceList v-else-if="result.type === 'traces' && result.traces.length" :traces="result.traces" @open="$emit('openTrace', $event)" />
  <AlertList v-else-if="result.type === 'alerts' && result.alerts.length" :alerts="result.alerts" />
  <p v-else-if="result.type !== 'series' && result.type !== 'table'" class="grid h-full place-items-center px-3 text-center text-muted">{{ t(`observe.dashboard.nothing.${result.type}`) }}</p>
  <p v-else class="grid h-full place-items-center px-3 text-center text-muted">{{ t("observe.dashboard.mismatch") }}</p>
</template>
