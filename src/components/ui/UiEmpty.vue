<script setup lang="ts">
import type { Component } from "vue";
defineProps<{ icon?: Component; title: string; body?: string; small?: boolean }>();
</script>
<template>
  <div class="mx-auto flex max-w-[420px] flex-col items-start gap-2 px-6" :class="small ? 'py-5' : 'py-12'">
    <component :is="icon" v-if="icon" :size="small ? 18 : 24" :stroke-width="1.5" class="text-faint" aria-hidden="true" />
    <p class="font-semibold" :class="!small && 'text-base'">{{ title }}</p>
    <p v-if="body" class="text-muted">{{ body }}</p>
    <div v-if="$slots.default" class="mt-2 flex flex-wrap gap-2"><slot /></div>
  </div>
</template>
