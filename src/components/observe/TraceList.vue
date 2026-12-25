<script setup lang="ts">
import { CircleAlert } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import type { TraceSummary } from "@/ipc/bindings/TraceSummary";
import { spanTime } from "@/lib/observe/explore";
import { fullMoment, shortMoment, useRows } from "@/lib/observe/explore-rows";

const props = defineProps<{ traces: TraceSummary[] }>();
const emit = defineEmits<{ open: [trace: TraceSummary] }>();
const { t } = useI18n();
const ROW = 30;
const box = ref<HTMLElement | null>(null);
const { drawn, offsets, total, active, onKey } = useRows(box, () => props.traces.map(() => ROW));
const longest = computed(() => props.traces.reduce((n, x) => Math.max(n, x.durationMs), 0));
</script>
<template>
  <div ref="box" class="@container h-full overflow-y-auto" role="list" :aria-label="t('observe.explore.signal.traces')" @keydown="onKey">
    <div class="relative" :style="{ height: `${total}px` }">
      <div v-for="i in drawn" :key="i" role="listitem" :aria-setsize="traces.length" :aria-posinset="i + 1" class="absolute inset-x-0" :style="{ transform: `translateY(${offsets[i]}px)` }">
        <button type="button" :data-row="i" :tabindex="i === active ? 0 : -1" class="row flex w-full items-center gap-3 border-b border-line px-3 text-left hover:bg-hover" :style="{ height: `${ROW}px` }" @focus="active = i" @click="emit('open', traces[i])">
          <span class="hidden shrink-0 font-mono text-xs tabular-nums text-muted @md:block" :title="fullMoment(traces[i].startMs)">{{ shortMoment(traces[i].startMs) }}</span>
          <span class="flex min-w-0 flex-1 items-center gap-1.5">
            <CircleAlert v-if="traces[i].error" :size="13" class="shrink-0 text-danger" :aria-label="t('observe.explore.withError')" />
            <span class="min-w-0 truncate">{{ traces[i].name }}</span>
          </span>
          <span class="hidden w-32 shrink-0 truncate text-xs text-muted @xl:block">{{ traces[i].service }}</span>
          <span v-if="traces[i].spans !== null" class="hidden w-16 shrink-0 text-right text-xs tabular-nums text-muted @2xl:block">{{ t("observe.explore.spans", { n: traces[i].spans }, traces[i].spans!) }}</span>
          <span class="hidden h-1.5 w-24 shrink-0 @xl:block" aria-hidden="true"><span class="block h-full min-w-0.5 rounded-[2px]" :style="{ width: `${longest ? (traces[i].durationMs / longest) * 100 : 0}%`, background: 'var(--tag-blue)' }" /></span>
          <span class="w-16 shrink-0 text-right tabular-nums">{{ spanTime(traces[i].durationMs) }}</span>
        </button>
      </div>
    </div>
  </div>
</template>
<style scoped>
.row:focus-visible {
  outline-offset: -2px;
}
</style>
