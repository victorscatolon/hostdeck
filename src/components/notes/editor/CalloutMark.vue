<script setup lang="ts">
import { ChevronRight } from "@lucide/vue";
import { computed } from "vue";
import { calloutStyle } from "@/lib/notes/markdown/callouts";
const props = defineProps<{ type: string; label: string; fold: boolean; folded: boolean }>();
const emit = defineEmits<{ toggle: [] }>();
const style = computed(() => calloutStyle(props.type));
</script>
<template>
  <span class="md-callout-mark"><component :is="style.icon" :size="15" class="md-callout-icon" aria-hidden="true" />{{ label }}<button v-if="fold" type="button" class="icon-btn size-[20px]!" :aria-label="$t('notes.editor.foldCallout')" :aria-expanded="!folded" @click="emit('toggle')"><ChevronRight :size="14" :class="!folded && 'rotate-90'" aria-hidden="true" /></button></span>
</template>
