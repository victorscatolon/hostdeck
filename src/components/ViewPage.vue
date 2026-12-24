<script setup lang="ts">
defineProps<{ title: string; body?: string; width?: number }>();
</script>
<template>
  <div class="h-full overflow-y-auto">
    <div class="px-6 pb-12 pt-5" :style="{ maxWidth: `${width ?? 960}px` }">
      <!-- O cabeçalho do painel já mostra o título; aqui ele fica só para leitores de tela. -->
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
