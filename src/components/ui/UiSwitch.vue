<script setup lang="ts">
import { SwitchRoot, SwitchThumb } from "reka-ui";
import { useId } from "vue";
const model = defineModel<boolean>({ required: true });
defineProps<{ label: string; hint?: string; disabled?: boolean }>();
const id = useId();
</script>
<template>
  <div class="flex items-start gap-3">
    <div class="min-w-0 flex-1">
      <label :for="id" class="font-medium">{{ label }}</label>
      <p v-if="hint" :id="`${id}-d`" class="mt-0.5 text-xs text-faint">{{ hint }}</p>
    </div>
    <SwitchRoot
      :id="id"
      v-model="model"
      :disabled="disabled"
      :aria-describedby="hint ? `${id}-d` : undefined"
      class="relative h-[18px] w-8 shrink-0 rounded-full border border-edge bg-panel disabled:opacity-45 data-[state=checked]:border-accent data-[state=checked]:bg-accent"
    >
      <SwitchThumb class="block size-3 translate-x-0.5 rounded-full bg-edge transition-transform data-[state=checked]:translate-x-4 data-[state=checked]:bg-on-accent" />
    </SwitchRoot>
  </div>
</template>
