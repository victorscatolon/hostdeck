<script setup lang="ts">
import { Copy, ExternalLink, ScrollText, Waypoints } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiError from "@/components/ui/UiError.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ErrorDetail } from "@/ipc/bindings/ErrorDetail";
import type { ErrorGroup } from "@/ipc/bindings/ErrorGroup";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { TimeRange } from "@/ipc/bindings/TimeRange";
import { observeError } from "@/ipc/commands";
import { formatNumber } from "@/lib/format";
import { around, webUrl } from "@/lib/observe/explore";
import { traceSources } from "@/lib/observe/explore-links";
import { copy, openWeb, useOperation } from "@/lib/observe/explore-query";
import { fullMoment, timeAgo } from "@/lib/observe/explore-rows";
import { sameSource, sourceTitle } from "@/lib/observe/sources";
import AttributeList from "./AttributeList.vue";
import HostLink from "./HostLink.vue";
import type { Step } from "./steps";

const props = defineProps<{ source: SourceRef; group: ErrorGroup; range: TimeRange }>();
const emit = defineEmits<{ go: [step: Step] }>();
const { t } = useI18n();
const { data: detail, error, busy, run } = useOperation<ErrorDetail>();
const load = () => void run((opId) => observeError(props.source, props.group.id, props.range, opId));
load();
const service = computed(() => detail.value?.service ?? props.group.service ?? "");
const openable = computed(() => (detail.value?.traceId ? traceSources(props.source) : []));
function openTrace(source: SourceRef) {
  const d = detail.value!;
  emit("go", { type: "trace", source, traceId: d.traceId!, range: around(d.atMs, d.atMs, 60), service: service.value });
}
const others = computed(() => openable.value.map((s) => ({ label: sourceTitle(s), icon: Waypoints, run: () => openTrace(s) })));
const openLogs = () => emit("go", { type: "logs", source: props.source, traceId: detail.value!.traceId, service: service.value, fromMs: detail.value!.atMs, toMs: detail.value!.atMs });
const asText = computed(() => [`${detail.value?.kind ?? props.group.kind}: ${detail.value?.message ?? props.group.message}`, detail.value?.stack].filter(Boolean).join("\n"));
</script>
<template>
  <div class="h-full overflow-y-auto">
    <div class="max-w-[1100px] px-4 pb-8 pt-3">
      <header>
        <div class="flex items-start gap-2">
          <h2 class="selectable min-w-0 flex-1 text-base font-semibold [overflow-wrap:anywhere]">{{ detail?.kind || group.kind || t("observe.explore.unknownError") }}</h2>
          <IconButton :icon="Copy" :label="t('observe.explore.copyError')" @click="copy(asText)" />
        </div>
        <p class="selectable max-h-40 overflow-y-auto whitespace-pre-wrap font-mono text-xs [overflow-wrap:anywhere]">{{ detail?.message ?? group.message }}</p>
        <p class="mt-1.5 flex flex-wrap gap-x-3 text-xs text-muted">
          <span v-if="service">{{ service }}</span>
          <span class="tabular-nums">{{ t("observe.explore.times", { n: formatNumber(group.count) }, group.count) }}</span>
          <span v-if="group.firstMs" :title="fullMoment(group.firstMs)">{{ t("observe.explore.first", { when: timeAgo(group.firstMs) }) }}</span>
          <span v-if="group.lastMs" :title="fullMoment(group.lastMs)">{{ t("observe.explore.last", { when: timeAgo(group.lastMs) }) }}</span>
        </p>
      </header>
      <p v-if="busy && !detail" class="flex items-center gap-2 py-6 text-muted" role="status"><UiSpinner />{{ t("observe.explore.loadingError") }}</p>
      <UiError v-else-if="error" class="mt-4" :error="error" inline :on-retry="load" />
      <template v-if="detail">
        <div class="mt-3 flex flex-wrap items-center gap-1.5 border-y border-line py-2">
          <template v-if="detail.traceId">
            <button v-if="openable.length && sameSource(openable[0], source)" type="button" class="btn btn-primary" @click="openTrace(source)"><Waypoints :size="14" aria-hidden="true" />{{ t("observe.explore.seeTrace") }}</button>
            <UiMenu v-else-if="openable.length" :items="others"><button type="button" class="btn btn-primary"><Waypoints :size="14" aria-hidden="true" />{{ t("observe.explore.seeTraceIn") }}</button></UiMenu>
          </template>
          <button type="button" class="btn" @click="openLogs"><ScrollText :size="14" aria-hidden="true" />{{ t(detail.traceId ? "observe.explore.traceLogs" : "observe.explore.nearLogs") }}</button>
          <button v-if="webUrl(detail.url)" type="button" class="btn" @click="openWeb(detail.url)"><ExternalLink :size="14" aria-hidden="true" />{{ t("observe.explore.openIn", { name: sourceTitle(source) }) }}</button>
          <span class="flex-1" />
          <HostLink :source="source" :service="service" />
        </div>
        <h3 class="mt-3 font-semibold">{{ t("observe.explore.latest") }} <span class="font-normal text-muted">{{ fullMoment(detail.atMs) }}</span></h3>
        <p v-if="!detail.traceId" class="mt-1 text-xs text-muted">{{ t("observe.explore.noTraceId") }}</p>
        <div v-if="detail.stack" class="mt-2">
          <div class="mb-1 flex items-center gap-1">
            <h4 class="text-xs font-medium text-muted">{{ t("observe.explore.stack") }}</h4>
            <IconButton class="size-5!" :icon="Copy" :size="12" :label="t('observe.explore.copyStack')" @click="copy(detail.stack)" />
          </div>
          <pre class="max-h-[50vh] overflow-auto rounded-md border border-line bg-panel px-3 py-2 font-mono text-xs">{{ detail.stack }}</pre>
        </div>
        <p v-else class="mt-2 text-xs text-muted">{{ t("observe.explore.noStack") }}</p>
        <AttributeList class="mt-4" :attributes="detail.attributes" />
      </template>
    </div>
  </div>
</template>
