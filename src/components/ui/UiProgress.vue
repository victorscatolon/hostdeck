<script setup lang="ts">
import { computed } from "vue";
const props = defineProps<{ done: number; total: number | null; label: string }>();
const ratio = computed(() => (props.total ? Math.min(1, props.done / props.total) : null));
</script>
<template>
  <div
    role="progressbar"
    :aria-label="label"
    :aria-valuenow="ratio === null ? undefined : Math.round(ratio * 100)"
    aria-valuemin="0"
    aria-valuemax="100"
    class="h-1 overflow-hidden rounded-full bg-hover"
  >
    <div class="h-full origin-left bg-accent transition-transform duration-200" :class="ratio === null && 'opacity-50'" :style="{ transform: `scaleX(${ratio ?? 1})` }" />
  </div>
</template>
