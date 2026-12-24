<script setup lang="ts">
import { TAG_COLORS } from "@/lib/defaults";
const model = defineModel<string | null>({ required: true });
defineProps<{ label: string }>();
</script>
<template>
  <div role="radiogroup" :aria-label="label" class="flex h-7 items-center gap-1.5">
    <button
      v-for="c in [null, ...TAG_COLORS]"
      :key="c ?? 'none'"
      type="button"
      role="radio"
      :aria-checked="model === c"
      :aria-label="$t(`colors.${c ?? 'none'}`)"
      :title="$t(`colors.${c ?? 'none'}`)"
      class="grid size-5 place-items-center rounded-sm border-2"
      :class="model === c ? 'border-text' : 'border-transparent'"
      @click="model = c"
    >
      <span class="size-3 rounded-[2px]" :class="!c && 'border border-edge'" :style="c ? { background: `var(--tag-${c})` } : undefined" />
    </button>
  </div>
</template>
