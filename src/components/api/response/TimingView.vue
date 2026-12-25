<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { ApiResponse } from "@/ipc/bindings/ApiResponse";
import { timingBars } from "@/lib/api/response";
import { formatDuration } from "@/lib/format";
const props = defineProps<{ response: ApiResponse }>();
const { t } = useI18n();
const bars = computed(() => timingBars(props.response.timings));
/** Below a millisecond the unit would always say 0. */
const show = (ms: number) => (ms > 0 && ms < 1 ? "< 1 ms" : formatDuration(ms));
</script>
<template>
  <div class="px-3 py-3">
    <table class="w-full max-w-[720px] text-xs" :aria-label="t('api.pane.timing.title')">
      <tbody>
        <tr v-for="b in bars" :key="b.step">
          <th scope="row" class="w-32 py-1 pr-3 text-left font-normal text-muted" :title="t(`api.pane.timing.${b.step}Hint`)">{{ t(`api.pane.timing.${b.step}`) }}</th>
          <td class="w-full"><div class="relative h-2.5" aria-hidden="true"><div class="absolute inset-y-0 min-w-[2px] rounded-[2px]" :class="b.step === 'waiting' ? 'bg-accent' : 'bg-edge'" :style="{ left: `${b.from * 100}%`, width: `${b.size * 100}%` }" /></div></td>
          <td class="whitespace-nowrap py-1 pl-3 text-right tabular-nums">{{ show(b.ms) }}</td>
        </tr>
        <tr class="border-t border-line"><th scope="row" class="py-1.5 text-left font-semibold">{{ t("api.pane.timing.total") }}</th><td /><td class="whitespace-nowrap pl-3 text-right font-semibold tabular-nums">{{ show(response.timings.total) }}</td></tr>
      </tbody>
    </table>
    <p v-if="response.reused" class="mt-2 text-xs text-muted">{{ t("api.pane.timing.reused") }}</p>
    <p v-if="response.remoteAddress" class="mt-2 text-xs text-muted">{{ t("api.pane.timing.address") }} <span class="selectable font-mono">{{ response.remoteAddress }}</span></p>
  </div>
</template>
