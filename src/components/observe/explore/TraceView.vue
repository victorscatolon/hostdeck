<script setup lang="ts">
import { Copy, ExternalLink, ScrollText, Waypoints } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { TimeRange } from "@/ipc/bindings/TimeRange";
import type { Trace } from "@/ipc/bindings/Trace";
import { observeTrace } from "@/ipc/commands";
import { spanTime, traceBounds, webUrl } from "@/lib/observe/explore";
import { copy, openWeb, useOperation } from "@/lib/observe/explore-query";
import { fullMoment } from "@/lib/observe/explore-rows";
import { sourceTitle } from "@/lib/observe/sources";
import HostLink from "./HostLink.vue";
import type { Step } from "./steps";
import TraceWaterfall from "./TraceWaterfall.vue";

const props = defineProps<{ source: SourceRef; traceId: string; range: TimeRange; service: string }>();
const emit = defineEmits<{ go: [step: Step] }>();
const { t } = useI18n();
const { data: trace, error, busy, run } = useOperation<Trace>();
const load = () => void run((opId) => observeTrace(props.source, props.traceId, props.range, opId));
load();
const bounds = computed(() => traceBounds(trace.value?.spans ?? []));
/** The first span without a parent, or the earliest one. */
const root = computed(() => {
  const spans = [...(trace.value?.spans ?? [])].sort((a, b) => a.startMs - b.startMs);
  return spans.find((s) => !s.parentId) ?? spans[0];
});
/** Service of the chosen span: the host and the logs follow it. */
const chosen = ref("");
const service = computed(() => chosen.value || props.service || root.value?.service || "");
const openLogs = () => emit("go", { type: "logs", source: props.source, traceId: props.traceId, service: service.value, fromMs: bounds.value.start, toMs: bounds.value.start + bounds.value.duration });
</script>
<template>
  <div class="flex h-full flex-col">
    <header class="shrink-0 border-b border-line px-4 py-2.5">
      <div class="flex flex-wrap items-baseline gap-x-3">
        <h2 class="selectable min-w-0 truncate text-base font-semibold">{{ root?.name ?? t("observe.explore.trace") }}</h2>
        <template v-if="root">
          <span class="font-semibold tabular-nums">{{ spanTime(bounds.duration) }}</span>
          <span class="text-xs text-muted">{{ fullMoment(bounds.start) }}</span>
        </template>
      </div>
      <p class="flex items-center gap-1 font-mono text-xs text-muted"><span class="selectable truncate">{{ traceId }}</span><IconButton class="size-5!" :icon="Copy" :size="12" :label="t('observe.explore.copyTraceId')" @click="copy(traceId)" /></p>
      <div v-if="root" class="mt-1.5 flex flex-wrap items-center gap-1.5">
        <button type="button" class="btn btn-primary" @click="openLogs"><ScrollText :size="14" aria-hidden="true" />{{ t("observe.explore.traceLogs") }}</button>
        <button v-if="webUrl(trace?.url)" type="button" class="btn" @click="openWeb(trace?.url)"><ExternalLink :size="14" aria-hidden="true" />{{ t("observe.explore.openIn", { name: sourceTitle(source) }) }}</button>
        <span class="flex-1" />
        <HostLink :key="service" :source="source" :service="service" />
      </div>
    </header>
    <p v-if="busy && !trace" class="flex items-center gap-2 px-4 py-6 text-muted" role="status"><UiSpinner />{{ t("observe.explore.loadingTrace") }}</p>
    <UiError v-else-if="error" :error="error" :on-retry="load" />
    <UiEmpty v-else-if="trace && !trace.spans.length" :icon="Waypoints" :title="t('observe.explore.traceEmpty')" :body="t('observe.explore.traceEmptyBody')" />
    <TraceWaterfall v-else-if="trace" class="min-h-0 flex-1" :trace="trace" @service="chosen = $event" />
  </div>
</template>
