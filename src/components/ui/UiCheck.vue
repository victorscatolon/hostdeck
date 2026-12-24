<script setup lang="ts">
import { Check, Minus } from "@lucide/vue";
import { CheckboxIndicator, CheckboxRoot } from "reka-ui";
import { useId } from "vue";
const model = defineModel<boolean | "indeterminate">({ required: true });
defineProps<{ label?: string; ariaLabel?: string; disabled?: boolean }>();
const id = useId();
</script>
<template>
  <span class="inline-flex min-w-0 items-center gap-2">
    <CheckboxRoot
      :id="id"
      v-model="model"
      :disabled="disabled"
      :aria-label="ariaLabel"
      class="grid size-4 shrink-0 place-items-center rounded-sm border border-edge bg-raised disabled:opacity-45 data-[state=checked]:border-accent data-[state=checked]:bg-accent data-[state=checked]:text-on-accent"
    >
      <CheckboxIndicator>
        <Minus v-if="model === 'indeterminate'" :size="12" :stroke-width="3" aria-hidden="true" />
        <Check v-else :size="12" :stroke-width="3" aria-hidden="true" />
      </CheckboxIndicator>
    </CheckboxRoot>
    <label v-if="label || $slots.default" :for="id" class="min-w-0"><slot>{{ label }}</slot></label>
  </span>
</template>
