<script setup lang="ts">
import { ArrowLeft } from "@lucide/vue";
import { nextTick, ref, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import type { ErrorGroup } from "@/ipc/bindings/ErrorGroup";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { TimeRange } from "@/ipc/bindings/TimeRange";
import { newId } from "@/lib/layout";
import { traceSources } from "@/lib/observe/explore-links";
import { capabilitiesFor } from "@/lib/observe/explore-query";
import { sourceTitle } from "@/lib/observe/sources";
import { useUi } from "@/stores/ui";
import ErrorView from "./ErrorView.vue";
import type { Step } from "./steps";
import TraceLogs from "./TraceLogs.vue";
import TraceView from "./TraceView.vue";

/** From an error to its trace, the logs and the host. Each step stays alive under the next one, so going back loses nothing. */
defineProps<{ title: string }>();
const { t } = useI18n();
const ui = useUi();
const root = ref<HTMLElement | null>(null);
const steps = shallowRef<{ id: string; step: Step; from: Element | null }[]>([]);
const label = (s: Step) => (s.type === "error" ? s.group.kind || t("observe.explore.unknownError") : t(`observe.explore.step.${s.type}`));

function push(step: Step) {
  steps.value = [...steps.value, { id: newId(), step, from: document.activeElement }];
  void nextTick(() => root.value?.querySelector<HTMLElement>("[data-back]")?.focus());
}
/** Leaves only the first `keep` steps. */
function back(keep = steps.value.length - 1) {
  const from = steps.value[keep]?.from;
  steps.value = steps.value.slice(0, Math.max(0, keep));
  void nextTick(() => {
    if (from instanceof HTMLElement && root.value?.contains(from)) from.focus({ preventScroll: true });
    else root.value?.querySelector<HTMLElement>("[data-back]")?.focus();
  });
}
function go(step: Step) {
  if (step.type !== "trace" || capabilitiesFor(step.source)?.trace) return push(step);
  // The trace of a log usually lives in another tool.
  const able = traceSources(step.source);
  if (!able.length) return void ui.info(t("observe.explore.noTraceSource"), t("observe.explore.noTraceSourceBody"));
  if (able.length === 1) return push({ ...step, source: able[0] });
  ui.open("notesPick", {
    title: t("observe.explore.seeTraceIn"),
    items: able.map((s, i) => ({ id: String(i), label: sourceTitle(s) })),
    resolve: (i) => i !== null && push({ ...step, source: able[Number(i)] }),
  });
}
const openError = (source: SourceRef, group: ErrorGroup, range: TimeRange) => go({ type: "error", source, group, range });
const openTrace = (source: SourceRef, traceId: string, range: TimeRange, service = "") => go({ type: "trace", source, traceId, range, service });
const reset = () => (steps.value = []);
function onKey(e: KeyboardEvent) {
  if (!steps.value.length || e.key !== "ArrowLeft" || !e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
  e.preventDefault();
  back();
}
defineExpose({ openError, openTrace, reset });
</script>
<template>
  <div ref="root" class="flex h-full flex-col" @keydown="onKey">
    <nav v-if="steps.length" class="flex h-8 shrink-0 items-center gap-1 border-b border-line bg-panel px-2 text-xs" :aria-label="t('observe.explore.path')">
      <button type="button" data-back class="btn btn-quiet h-6! px-1.5! text-xs" :title="`${t('common.back')} (Alt+←)`" @click="back()"><ArrowLeft :size="13" aria-hidden="true" />{{ t("common.back") }}</button>
      <ol class="flex min-w-0 items-center gap-1">
        <li class="shrink-0"><button type="button" class="rounded-sm px-1 text-muted hover:text-text hover:underline" @click="back(0)">{{ title }}</button></li>
        <li v-for="(s, i) in steps" :key="s.id" class="flex min-w-0 items-center gap-1" :class="i < steps.length - 1 && 'max-w-60'">
          <span class="text-faint" aria-hidden="true">/</span>
          <button v-if="i < steps.length - 1" type="button" class="min-w-0 truncate rounded-sm px-1 text-muted hover:text-text hover:underline" @click="back(i + 1)">{{ label(s.step) }}</button>
          <span v-else class="min-w-0 truncate px-1 font-medium" aria-current="page">{{ label(s.step) }}</span>
        </li>
      </ol>
    </nav>
    <div v-show="!steps.length" class="min-h-0 flex-1"><slot /></div>
    <div v-for="(s, i) in steps" v-show="i === steps.length - 1" :key="s.id" class="min-h-0 flex-1">
      <ErrorView v-if="s.step.type === 'error'" :source="s.step.source" :group="s.step.group" :range="s.step.range" @go="go" />
      <TraceView v-else-if="s.step.type === 'trace'" :source="s.step.source" :trace-id="s.step.traceId" :range="s.step.range" :service="s.step.service" @go="go" />
      <TraceLogs v-else :source="s.step.source" :trace-id="s.step.traceId" :service="s.step.service" :from-ms="s.step.fromMs" :to-ms="s.step.toMs" @go="go" />
    </div>
  </div>
</template>
