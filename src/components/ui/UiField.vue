<script setup lang="ts">
import { useId } from "vue";
defineProps<{ label: string; hint?: string; error?: string | null; optional?: boolean }>();
const id = useId();
</script>
<template>
  <div class="min-w-0">
    <label :for="id" class="mb-1 block text-xs font-medium text-muted">
      {{ label }}<span v-if="optional" class="font-normal text-faint"> ({{ $t("common.optional") }})</span>
    </label>
    <slot :id="id" :invalid="!!error" :describedby="error || hint ? `${id}-d` : undefined" />
    <p v-if="error || hint" :id="`${id}-d`" class="mt-1 text-xs" :class="error ? 'text-danger' : 'text-faint'">{{ error || hint }}</p>
  </div>
</template>
