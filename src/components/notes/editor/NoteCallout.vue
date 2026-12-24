<script setup lang="ts">
import { ChevronRight } from "@lucide/vue";
import { computed, ref, useId, watch } from "vue";
import { calloutStyle } from "@/lib/notes/markdown/callouts";
const props = defineProps<{ type: string; fold: "" | "+" | "-" }>();
defineSlots<{ title(): unknown; default?(): unknown }>();
const style = computed(() => calloutStyle(props.type));
const open = ref(props.fold !== "-");
watch(() => props.fold, (f) => (open.value = f !== "-"));
const id = useId();
</script>
<template>
  <div class="md-callout" :data-tone="style.tone" role="note">
    <component :is="fold ? 'button' : 'div'" class="md-callout-title" :type="fold ? 'button' : undefined" :aria-expanded="fold ? open : undefined" :aria-controls="fold ? id : undefined" @click="fold && (open = !open)">
      <component :is="style.icon" :size="15" class="md-callout-icon" aria-hidden="true" />
      <span class="min-w-0"><slot name="title" /></span>
      <ChevronRight v-if="fold" :size="14" class="shrink-0 text-muted" :class="open && 'rotate-90'" aria-hidden="true" />
    </component>
    <div v-if="$slots.default" v-show="open" :id="id" class="md-callout-body"><slot /></div>
  </div>
</template>
