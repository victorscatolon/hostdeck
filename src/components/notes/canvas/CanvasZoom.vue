<script setup lang="ts">
import { Maximize, Minus, Plus } from "@lucide/vue";
import { computed } from "vue";
import IconButton from "@/components/ui/IconButton.vue";

/** Apart from the board, so that moving around does not draw the board again. */
const props = defineProps<{ zoom: () => number }>();
defineEmits<{ by: [factor: number]; reset: []; fit: [] }>();
const percent = computed(() => `${Math.round(props.zoom() * 100)}%`);
</script>
<template>
  <div role="toolbar" :aria-label="$t('notes.canvas.view')" class="flex items-center gap-0.5 rounded-lg border border-line bg-raised p-1">
    <IconButton :icon="Minus" :label="$t('notes.canvas.zoomOut')" combo="-" @click="$emit('by', 1 / 1.25)" />
    <button type="button" class="btn btn-quiet h-[26px]! w-12 px-0! text-xs tabular-nums" :title="$t('notes.canvas.zoomReset')" :aria-label="`${$t('notes.canvas.zoomReset')} (${percent})`" @click="$emit('reset')">{{ percent }}</button>
    <IconButton :icon="Plus" :label="$t('notes.canvas.zoomIn')" combo="+" @click="$emit('by', 1.25)" />
    <IconButton :icon="Maximize" :label="$t('notes.canvas.zoomFit')" combo="Shift+1" @click="$emit('fit')" />
  </div>
</template>
