<script setup lang="ts">
import { CircleCheck, CircleDashed, CircleMinus, CircleX, TriangleAlert } from "@lucide/vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import { useVirtualRows } from "@/components/notes/sidebar/virtual";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import type { ApiRunStep } from "@/ipc/bindings/ApiRunStep";
import { isBad, stepState, type StepState } from "@/lib/api/collections/run";
import { methodClass, methodLabel } from "@/lib/api/method";
import { formatDuration } from "@/lib/format";
import StepDetail from "./StepDetail.vue";
/** Responses as they arrive, by iteration. */
const props = defineProps<{ steps: readonly ApiRunStep[]; iterations: number; running: boolean }>();
defineEmits<{ open: [requestId: string] }>();
const { t } = useI18n();
const ROW = 28;
const filter = ref<"all" | "failures">("all");
const bad = computed(() => props.steps.filter(isBad));
const tabs = computed(() => [
  { id: "all" as const, label: t("api.shell.runner.all") },
  { id: "failures" as const, label: t("api.shell.runner.failures", { n: bad.value.length }) },
]);
type Row = { type: "iteration"; n: number } | { type: "step"; step: ApiRunStep };
const rows = computed<Row[]>(() => {
  const out: Row[] = [];
  let last = 0;
  for (const step of filter.value === "all" ? props.steps : bad.value) {
    if (props.iterations > 1 && step.iteration !== last) out.push({ type: "iteration", n: (last = step.iteration) });
    out.push({ type: "step", step });
  }
  return out;
});
const box = ref<HTMLElement | null>(null);
const { start, end, total, onScroll, show } = useVirtualRows(box, () => rows.value.length, ROW);
/** Follows the last response until the user scrolls up or chooses one. */
let following = true;
function scrolled() {
  onScroll();
  const el = box.value;
  if (el) following = el.scrollHeight - el.scrollTop - el.clientHeight < ROW;
}
watch(() => rows.value.length, (n) => props.running && following && !chosen.value && requestAnimationFrame(() => show(n - 1)), { flush: "post" });
const chosen = ref<ApiRunStep | null>(null);
// At the end, the first failure is what the user wants to read.
watch(() => props.running, (on) => {
  if (!on && !chosen.value && bad.value.length) chosen.value = bad.value[0];
}, { immediate: true });
const ICON: Record<StepState, typeof CircleX> = { passed: CircleCheck, failed: CircleX, error: TriangleAlert, skipped: CircleMinus, plain: CircleDashed };
const TONE: Record<StepState, string> = { passed: "text-accent", failed: "text-danger", error: "text-danger", skipped: "text-faint", plain: "text-faint" };
function byKey(e: KeyboardEvent) {
  const step = e.key === "ArrowUp" ? -1 : e.key === "ArrowDown" ? 1 : 0;
  if (!step) return;
  e.preventDefault();
  let at = rows.value.findIndex((r) => r.type === "step" && r.step === chosen.value) + step;
  while (rows.value[at]?.type === "iteration") at += step;
  const row = rows.value[at];
  if (row?.type !== "step") return;
  chosen.value = row.step;
  show(at);
}
const testsOf = (s: ApiRunStep) => (s.result.tests.length ? `${s.result.tests.filter((x) => x.status === "passed").length}/${s.result.tests.length}` : "");
</script>
<template>
  <div class="@container flex min-h-0 flex-1 flex-col">
    <div class="flex min-h-0 flex-1 flex-col @3xl:flex-row">
      <section class="flex min-h-0 min-w-0 flex-1 flex-col @3xl:max-w-[46%] @3xl:border-r @3xl:border-line">
        <SegmentedTabs v-model="filter" class="shrink-0 border-b border-line px-2 py-1" :items="tabs" :label="t('api.shell.runner.show')" />
        <div ref="box" class="min-h-0 flex-1 overflow-y-auto focus-visible:-outline-offset-2" role="listbox" tabindex="0" :aria-label="t('api.shell.runner.results')" @scroll="scrolled" @keydown="byKey">
          <UiEmpty v-if="!rows.length" small :title="t(filter === 'failures' ? 'api.shell.runner.noFailures' : 'api.shell.runner.waiting')" />
          <div v-else class="relative" :style="{ height: `${total}px` }">
            <template v-for="(row, i) in rows.slice(start, end)" :key="start + i">
              <div v-if="row.type === 'iteration'" role="presentation" class="absolute inset-x-0 flex h-7 items-end px-3 pb-1 text-xs font-semibold text-muted" :style="{ top: `${(start + i) * ROW}px` }">{{ t("api.shell.runner.iteration", { n: row.n }) }}</div>
              <div v-else role="option" :aria-selected="row.step === chosen" class="absolute inset-x-0 flex h-7 cursor-default items-center gap-2 px-3" :class="row.step === chosen ? 'bg-accent-soft' : 'hover:bg-hover'" :style="{ top: `${(start + i) * ROW}px` }" @click="chosen = row.step">
                <component :is="ICON[stepState(row.step)]" :size="14" class="shrink-0" :class="TONE[stepState(row.step)]" role="img" :aria-label="t(`api.shell.runner.state.${stepState(row.step)}`)" />
                <span class="w-10 shrink-0 font-mono text-2xs font-semibold" :class="methodClass(row.step.method)">{{ methodLabel(row.step.method) }}</span>
                <span class="min-w-0 flex-1 truncate" :title="row.step.folder ? `${row.step.folder} / ${row.step.name}` : row.step.name">{{ row.step.name }}</span>
                <span class="w-9 shrink-0 text-right text-xs tabular-nums text-muted">{{ testsOf(row.step) }}</span>
                <span class="w-9 shrink-0 text-right font-mono text-xs" :class="(row.step.result.response?.status ?? 0) >= 400 && 'text-danger'">{{ row.step.result.response?.status }}</span>
                <span class="w-14 shrink-0 text-right text-xs tabular-nums text-muted">{{ row.step.result.response ? formatDuration(row.step.result.response.timings.total) : "" }}</span>
              </div>
            </template>
          </div>
        </div>
      </section>
      <div class="min-h-0 min-w-0 flex-1 border-t border-line @3xl:border-t-0">
        <StepDetail v-if="chosen" :step="chosen" @open="$emit('open', chosen.requestId)" />
        <UiEmpty v-else small :title="t('api.shell.runner.choice')" />
      </div>
    </div>
  </div>
</template>
