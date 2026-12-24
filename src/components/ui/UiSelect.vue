<script setup lang="ts">
import { Check, ChevronDown } from "@lucide/vue";
import { SelectContent, SelectItem, SelectItemIndicator, SelectItemText, SelectPortal, SelectRoot, SelectTrigger, SelectViewport } from "reka-ui";
import { computed } from "vue";
import type { SelectOption } from "./types";

defineOptions({ inheritAttrs: false });
const model = defineModel<string>({ required: true });
const props = defineProps<{ options: SelectOption[]; id?: string; label?: string; placeholder?: string; disabled?: boolean; quiet?: boolean }>();
// Reka reserves the empty string for "no value".
const EMPTY = "\u0000";
const inner = computed({ get: () => model.value || EMPTY, set: (v) => (model.value = v === EMPTY ? "" : v) });
const current = computed(() => props.options.find((o) => o.value === model.value)?.label);
</script>
<template>
  <SelectRoot v-model="inner" :disabled="disabled">
    <SelectTrigger
      :id="id"
      class="field flex items-center gap-1.5 text-left"
      :class="quiet && 'border-transparent bg-transparent hover:bg-hover'"
      :aria-label="label"
      v-bind="$attrs"
    >
      <slot name="icon" :value="model" />
      <span class="min-w-0 flex-1 truncate" :class="!current && 'text-faint'">{{ current ?? placeholder }}</span>
      <ChevronDown :size="14" class="shrink-0 text-muted" aria-hidden="true" />
    </SelectTrigger>
    <SelectPortal>
      <SelectContent class="menu" position="popper" :side-offset="4" :collision-padding="8">
        <SelectViewport>
          <SelectItem v-for="o in options" :key="o.value" :value="o.value || EMPTY" :disabled="o.disabled" class="menu-item">
            <span class="grid w-4 place-items-center text-muted"><SelectItemIndicator><Check :size="14" aria-hidden="true" /></SelectItemIndicator></span>
            <slot name="icon" :value="o.value" />
            <SelectItemText class="truncate">{{ o.label }}</SelectItemText>
          </SelectItem>
        </SelectViewport>
      </SelectContent>
    </SelectPortal>
  </SelectRoot>
</template>
