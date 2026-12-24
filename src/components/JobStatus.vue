<script setup lang="ts">
import type { JobProgress } from "@/ipc/bindings/JobProgress";
import { formatBytes, formatNumber } from "@/lib/format";
import UiProgress from "./ui/UiProgress.vue";
defineProps<{ progress: JobProgress | null; label: string }>();
const show = (n: number, unit: string) => (unit === "bytes" ? formatBytes(n) : formatNumber(n));
</script>
<template>
  <div role="status">
    <p class="mb-1.5 flex justify-between gap-4"><span>{{ label }}</span>
      <span v-if="progress" class="tabular-nums text-muted">{{ show(progress.done, progress.unit) }}{{ progress.total ? ` / ${show(progress.total, progress.unit)}` : "" }}{{ progress.unit === "rows" ? ` ${$t("results.rowsUnit")}` : "" }}</span></p>
    <UiProgress :done="progress?.done ?? 0" :total="progress?.total ?? null" :label="label" />
  </div>
</template>
