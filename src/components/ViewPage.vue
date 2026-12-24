<script setup lang="ts">
defineProps<{ title: string; body?: string; width?: number }>();
</script>
<template>
  <div class="h-full overflow-y-auto">
    <div class="px-6 pb-12 pt-5" :style="{ maxWidth: `${width ?? 960}px` }">
      <!-- The pane header already shows the title; here it is only for screen readers. -->
      <h1 class="sr-only">{{ title }}</h1>
      <header v-if="body || $slots.actions" class="mb-5 flex items-center gap-4">
        <p class="min-w-0 max-w-[68ch] text-muted">{{ body }}</p>
        <span class="flex-1" />
        <slot name="actions" />
      </header>
      <slot />
    </div>
  </div>
</template>
