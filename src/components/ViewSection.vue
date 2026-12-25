<script setup lang="ts">
defineProps<{ title: string; body?: string }>();
</script>
<template>
  <section class="mb-8 last:mb-0" :aria-label="title">
    <header class="mb-2 flex flex-wrap items-center gap-x-4 gap-y-2">
      <div class="min-w-60 flex-1">
        <h2 class="text-base font-semibold">{{ title }}</h2>
        <p v-if="body" class="max-w-[68ch] text-muted">{{ body }}</p>
      </div>
      <div v-if="$slots.actions" class="flex flex-wrap items-center gap-2"><slot name="actions" /></div>
    </header>
    <slot />
  </section>
</template>
