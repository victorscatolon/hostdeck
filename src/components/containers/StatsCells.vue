<script setup lang="ts">
/** Apart from the row, so that a new reading every few seconds only draws this. */
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { ContainerStats } from "@/ipc/bindings/ContainerStats";
import { formatBytes } from "@/lib/format";
const props = defineProps<{ id: string; stats: ReadonlyMap<string, ContainerStats> }>();
const { t, locale } = useI18n();
const now = computed(() => props.stats.get(props.id));
const cpu = computed(() => {
  const n = now.value?.cpuPercent;
  return n === null || n === undefined ? "" : `${n.toLocaleString(locale.value, { minimumFractionDigits: 1, maximumFractionDigits: 1 })}%`;
});
const memory = computed(() => (now.value ? formatBytes(now.value.memoryBytes) : ""));
const limit = computed(() => (now.value?.memoryLimit ? t("containers.limitOf", { used: memory.value, limit: formatBytes(now.value.memoryLimit) }) : memory.value));
</script>
<template>
  <span class="c-stats truncate text-right tabular-nums" data-cell="cpu">{{ cpu }}</span>
  <span class="c-stats truncate text-right tabular-nums" data-cell="memory" :title="limit">{{ memory }}</span>
</template>
