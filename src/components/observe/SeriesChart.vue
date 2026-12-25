<script setup lang="ts">
import { ChartLine, Table2 } from "@lucide/vue";
import type uPlot from "uplot";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, useTemplateRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import type { Series } from "@/ipc/bindings/Series";
import type { TimeRange } from "@/ipc/bindings/TimeRange";
import { alignSeries, assignSlots, axisSteps, displayNames, nearestValue, pickSeries, seriesKey, slotDashed, slotToken, summarize, valueRange } from "@/lib/observe/chart";
import { formatMoment, formatValue } from "@/lib/observe/format";
import { usePrefs } from "@/stores/prefs";

/** Fills the parent. `label` names the chart for screen readers. */
const props = defineProps<{ series: Series[]; range: TimeRange; label: string; /** Without legend, for small charts. */ compact?: boolean }>();
const { t, locale } = useI18n();
const prefs = usePrefs();
const MAX_ROWS = 500;

// Two scales in the same chart would suggest a relation that does not exist: only one unit is drawn.
const unit = computed(() => {
  const count = new Map<Series["unit"], number>();
  for (const s of props.series) count.set(s.unit, (count.get(s.unit) ?? 0) + 1);
  return [...count].sort((a, b) => b[1] - a[1])[0]?.[0] ?? "none";
});
const sameUnit = computed(() => props.series.filter((s) => s.unit === unit.value));
const picked = computed(() => pickSeries(sameUnit.value));
let slots = new Map<string, number>();
const lines = computed(() => {
  const { shown } = picked.value;
  const keys = shown.map(seriesKey);
  slots = assignSlots(slots, keys);
  const names = displayNames(shown);
  return shown.map((series, i) => ({ key: keys[i], name: names[i], slot: slots.get(keys[i])!, summary: summarize(series) }));
});
const aligned = computed(() => alignSeries(picked.value.shown));
const empty = computed(() => lines.value.every((l) => l.summary.last === null));
const off = ref(new Set<string>());
const visible = computed(() => lines.value.map((l) => !off.value.has(l.key)));
function toggle(key: string) {
  const next = new Set(off.value);
  if (!next.delete(key)) next.add(key);
  off.value = next;
}
const span = computed(() => props.range.toMs - props.range.fromMs);
const notes = computed(() => [
  ...(picked.value.hidden ? [t("observe.dashboard.chart.capped", { shown: picked.value.shown.length, total: sameUnit.value.length })] : []),
  ...(sameUnit.value.length < props.series.length ? [t("observe.dashboard.chart.otherUnits", { n: props.series.length - sameUnit.value.length })] : []),
]);
const spoken = computed(() =>
  empty.value ? t("observe.dashboard.chart.empty") : lines.value.map((l) => t("observe.dashboard.chart.summary", { name: l.name, last: formatValue(l.summary.last, unit.value), min: formatValue(l.summary.min, unit.value), max: formatValue(l.summary.max, unit.value) })).join("; "),
);

// Drawing
const host = useTemplateRef<HTMLDivElement>("host");
const plot = shallowRef<uPlot | null>(null);
const cursor = ref<{ index: number; left: number } | null>(null);
/** Only what the keyboard points at is read aloud. */
const announced = ref("");
const token = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(`--${name}`).trim();
let library: typeof uPlot | null = null;
let observer: ResizeObserver | undefined;
let gone = false;

/** Half of the widest label, with what the padding of the right side leaves. */
const LABEL_EDGE = 20;
const xTicks = (u: uPlot, splits: number[], _axis: number, _space: number, step: number) =>
  splits.map((s, i) => {
    if (u.valToPos(s, "x") > u.bbox.width / devicePixelRatio - LABEL_EDGE) return "";
    const at = new Date(s * 1000);
    const day = () => at.toLocaleDateString(locale.value, { month: "2-digit", day: "2-digit" });
    if (step >= 86_400) return day();
    const time = at.toLocaleTimeString(locale.value, { hour: "2-digit", minute: "2-digit", ...(step < 60 && { second: "2-digit" }) });
    const turned = i > 0 && new Date(splits[i - 1] * 1000).getDate() !== at.getDate();
    return turned ? `${time}\n${day()}` : time;
  });
const range = () => props.range;
function options(width: number, height: number): uPlot.Options {
  const font = '11px "Plex Sans", system-ui, sans-serif';
  const single = lines.value.length === 1;
  return {
    width,
    height,
    padding: [8, 10, 0, 0],
    legend: { show: false },
    cursor: { drag: { x: false, y: false }, y: false, points: { size: 8, width: 2, stroke: () => token("bg") } },
    scales: {
      x: { time: true, range: () => [range().fromMs / 1000, Math.max(range().toMs / 1000, aligned.value[0].at(-1) ?? 0)] },
      y: { range: (_, min, max) => valueRange(min, max, unit.value) },
    },
    axes: [
      { stroke: () => token("muted"), font, grid: { show: false }, ticks: { stroke: () => token("line"), width: 1, size: 4 }, space: 64, size: () => (new Date(range().fromMs).getDate() === new Date(range().toMs).getDate() ? 24 : 36), gap: 4, values: xTicks },
      {
        stroke: () => token("muted"),
        font,
        grid: { stroke: () => token("line"), width: 1 },
        ticks: { show: false },
        space: 34,
        gap: 6,
        incrs: axisSteps(unit.value),
        values: (_, splits) => splits.map((v) => formatValue(v, unit.value)),
        size: (_, values) => Math.max(30, ...(values ?? []).map((v) => v.length * 6.2 + 14)),
      },
    ],
    series: [
      {},
      ...lines.value.map((l, i) => ({
        label: l.name,
        show: visible.value[i],
        width: 2,
        stroke: () => token(slotToken(l.slot)),
        fill: () => (single ? `${token(slotToken(l.slot))}1a` : "transparent"),
        dash: slotDashed(l.slot) ? [6, 4] : undefined,
        points: { size: 5 },
      })),
    ],
    hooks: {
      setCursor: [
        (u) => {
          const { idx, left } = u.cursor;
          cursor.value = idx === null || idx === undefined || left === undefined || left < 0 ? null : { index: idx, left: left + u.bbox.left / devicePixelRatio };
        },
      ],
    },
  };
}
function build() {
  plot.value?.destroy();
  plot.value = null;
  cursor.value = null;
  const el = host.value;
  if (!library || !el || empty.value || !el.clientWidth || !el.clientHeight) return;
  plot.value = new library(options(el.clientWidth, el.clientHeight), aligned.value, el);
}
function resize() {
  const el = host.value;
  if (!el?.clientWidth || !el.clientHeight) return;
  if (plot.value) plot.value.setSize({ width: el.clientWidth, height: el.clientHeight });
  else build();
}

const asTable = ref(false);
async function start() {
  if (!library) {
    const [module] = await Promise.all([import("uplot"), import("uplot/dist/uPlot.min.css")]);
    library = module.default;
  }
  if (gone || !host.value) return;
  observer ??= new ResizeObserver(resize);
  observer.disconnect();
  observer.observe(host.value);
  build();
}
onMounted(start);
onBeforeUnmount(() => {
  gone = true;
  observer?.disconnect();
  plot.value?.destroy();
});
watch(asTable, async (on) => {
  if (on) {
    observer?.disconnect();
    plot.value?.destroy();
    plot.value = null;
    cursor.value = null;
    return;
  }
  await nextTick();
  await start();
});
/** What asks for another chart; anything else is only new data. */
const shape = computed(() => JSON.stringify([lines.value.map((l) => [l.key, l.slot]), unit.value, empty.value, locale.value]));
watch(shape, build, { flush: "post" });
watch([aligned, () => props.range], () => plot.value?.setData(aligned.value), { flush: "post" });
watch(visible, (now) => now.forEach((show, i) => plot.value?.series[i + 1] && plot.value.series[i + 1].show !== show && plot.value.setSeries(i + 1, { show })), { flush: "post" });
watch(() => prefs.theme, () => plot.value?.redraw(false), { flush: "post" });

const valuesAt = (index: number) =>
  lines.value.flatMap((l, i) => (visible.value[i] ? [{ ...l, value: formatValue(nearestValue(aligned.value[i + 1] as (number | null | undefined)[], index), unit.value) }] : []));
const momentAt = (index: number) => formatMoment(aligned.value[0][index] * 1000, span.value);
const reading = computed(() => (cursor.value && cursor.value.index < aligned.value[0].length ? { at: momentAt(cursor.value.index), values: valuesAt(cursor.value.index) } : null));
/** Beside the pointer, on the side with more room. */
const tipStyle = computed(() => {
  const left = cursor.value?.left ?? 0;
  const width = host.value?.clientWidth ?? 0;
  if (width < 320) return left > width / 2 ? { left: "0" } : { right: "0" };
  return left > width / 2 ? { right: `${width - left + 12}px` } : { left: `${left + 12}px` };
});
function onKey(e: KeyboardEvent) {
  const u = plot.value;
  const last = aligned.value[0].length - 1;
  if (!u || last < 0) return;
  if (e.key === "Escape" && cursor.value) {
    e.stopPropagation();
    return u.setCursor({ left: -10, top: -10 });
  }
  const at = cursor.value?.index;
  const jump = Math.max(1, Math.round(last / 10));
  const to = { ArrowLeft: (at ?? last + 1) - 1, ArrowRight: (at ?? last - 1) + 1, PageUp: (at ?? last) - jump, PageDown: (at ?? last) + jump, Home: 0, End: last }[e.key];
  if (to === undefined) return;
  e.preventDefault();
  const index = Math.min(last, Math.max(0, to));
  u.setCursor({ left: u.valToPos(aligned.value[0][index], "x"), top: 1 });
  announced.value = `${momentAt(index)}: ${valuesAt(index).map((v) => `${v.name} ${v.value}`).join(", ")}`;
}
const leave = () => plot.value?.setCursor({ left: -10, top: -10 });

/** Most recent first. */
const rows = computed(() => {
  if (!asTable.value) return [];
  const [moments, ...columns] = aligned.value;
  return moments.map((at, i) => ({ at, values: columns.map((c) => c[i]) })).reverse().filter((r) => r.values.some((v) => typeof v === "number")).slice(0, MAX_ROWS);
});
</script>
<template>
  <div class="group/chart relative flex h-full min-h-0 w-full flex-col">
    <div v-if="asTable" class="mr-8 min-h-0 flex-1 overflow-auto" tabindex="0" role="region" :aria-label="label">
      <table class="selectable w-full border-collapse text-xs tabular-nums">
        <thead class="sticky top-0 bg-bg">
          <tr class="border-b border-line text-left text-muted"><th scope="col" class="py-1 pr-3 font-medium">{{ t("observe.dashboard.chart.time") }}</th><th v-for="l in lines" :key="l.key" scope="col" class="max-w-40 truncate py-1 pr-3 text-right font-medium" :title="l.name">{{ l.name }}</th></tr>
        </thead>
        <tbody>
          <tr v-for="r in rows" :key="r.at" class="border-b border-line"><th scope="row" class="whitespace-nowrap py-0.5 pr-3 text-left font-normal text-muted">{{ formatMoment(r.at * 1000, span) }}</th><td v-for="(v, i) in r.values" :key="i" class="whitespace-nowrap py-0.5 pr-3 text-right">{{ v === undefined ? "" : formatValue(v, unit) }}</td></tr>
        </tbody>
      </table>
    </div>
    <p v-else-if="empty" class="grid min-h-0 flex-1 place-items-center text-muted">{{ t("observe.dashboard.chart.empty") }}</p>
    <div v-show="!asTable && !empty" class="relative min-h-0 flex-1 rounded-sm" :tabindex="empty ? -1 : 0" role="group" :aria-label="`${label}. ${spoken}`" @keydown="onKey" @blur="leave">
      <div v-if="!asTable" ref="host" class="absolute inset-0 overflow-hidden [&_.u-cursor-x]:border-faint! [&_.u-cursor-x]:border-solid!" aria-hidden="true" @pointerleave="leave" />
      <div v-if="reading" class="pointer-events-none absolute top-1 z-10 w-max max-w-[70%] rounded-md border border-line bg-raised px-2.5 py-1.5 text-xs shadow-pop" :style="tipStyle" aria-hidden="true">
        <p class="mb-0.5 tabular-nums text-muted">{{ reading.at }}</p>
        <p v-for="v in reading.values" :key="v.key" class="flex items-center gap-1.5">
          <span class="w-3 shrink-0 border-t-2" :class="slotDashed(v.slot) && 'border-dashed'" :style="{ borderColor: `var(--${slotToken(v.slot)})` }" />
          <span class="whitespace-nowrap font-semibold tabular-nums">{{ v.value }}</span><span class="min-w-0 truncate text-muted">{{ v.name }}</span>
        </p>
      </div>
      <p class="sr-only" aria-live="polite">{{ announced }}</p>
    </div>
    <div v-if="!asTable && !compact && !empty && lines.length > 1" class="mt-1 flex max-h-[min(84px,34%)] shrink-0 flex-wrap gap-x-1 overflow-y-auto" role="group" :aria-label="t('observe.dashboard.chart.legend')">
      <button v-for="l in lines" :key="l.key" type="button" class="flex h-6 min-w-0 max-w-full items-center gap-1.5 rounded-sm px-1.5 text-xs hover:bg-hover focus-visible:-outline-offset-2" :class="off.has(l.key) && 'text-faint line-through'" :aria-pressed="!off.has(l.key)" :title="l.name" @click="toggle(l.key)">
        <span class="w-3.5 shrink-0 border-t-2" :class="[slotDashed(l.slot) && 'border-dashed', off.has(l.key) && 'opacity-30']" :style="{ borderColor: `var(--${slotToken(l.slot)})` }" aria-hidden="true" />
        <span class="max-w-52 truncate">{{ l.name }}</span>
        <span class="tabular-nums text-muted">{{ formatValue(l.summary.last, unit) }}</span>
      </button>
    </div>
    <p v-for="n in notes" :key="n" class="shrink-0 px-1.5 text-xs text-faint">{{ n }}</p>
    <IconButton v-if="!empty" class="absolute! right-0 top-0 z-10 border border-line bg-raised opacity-0 focus-visible:opacity-100 group-hover/chart:opacity-100" :class="asTable && 'opacity-100'" :icon="asTable ? ChartLine : Table2" :size="13" :label="t(asTable ? 'observe.dashboard.chart.showChart' : 'observe.dashboard.chart.showTable')" @click="asTable = !asTable" />
  </div>
</template>
