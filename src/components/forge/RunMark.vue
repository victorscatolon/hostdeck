<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { RunState } from "@/ipc/bindings/RunState";
import { RUN_ICONS } from "@/lib/forge/pulls";
/** State of a pipeline or job, by shape and text, not only by colour. */
const props = defineProps<{ state: RunState; text?: boolean }>();
const { t } = useI18n();
const label = computed(() => t(`forge.run.${props.state}`));
</script>
<template>
  <span class="inline-flex shrink-0 items-center gap-1" :class="state === 'failed' ? 'text-danger' : state === 'success' || state === 'running' ? 'text-accent' : 'text-muted'">
    <component :is="RUN_ICONS[state]" :size="14" aria-hidden="true" /><span :class="!text && 'sr-only'">{{ label }}</span>
  </span>
</template>
