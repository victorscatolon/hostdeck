<script setup lang="ts">
import { Search } from "@lucide/vue";
import { ref } from "vue";
const model = defineModel<string>({ required: true });
defineProps<{ label: string }>();
const input = ref<HTMLInputElement | null>(null);
defineExpose({ focus: () => input.value?.focus(), select: () => input.value?.select() });
</script>
<template>
  <div class="relative min-w-40 max-w-96 flex-1">
    <Search :size="13" class="pointer-events-none absolute left-2 top-[7.5px] text-faint" aria-hidden="true" />
    <input ref="input" v-model="model" type="text" class="field pl-7" :placeholder="label" :aria-label="label" @keydown.esc="model = ''" />
  </div>
</template>
