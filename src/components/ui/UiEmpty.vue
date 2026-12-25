<script setup lang="ts">
import type { Component } from "vue";
/** `fill`: in the middle of the space it is in, for a whole page or panel. */
defineProps<{ icon?: Component; title: string; body?: string; small?: boolean; fill?: boolean }>();
</script>
<template>
  <div class="mx-auto flex max-w-[460px] flex-col items-center gap-2 px-6 text-center" :class="[small ? 'py-5' : 'py-12', fill && 'min-h-full justify-center']">
    <component :is="icon" v-if="icon" :size="small ? 18 : 28" :stroke-width="1.5" class="shrink-0 text-faint" aria-hidden="true" />
    <p class="font-semibold" :class="!small && 'text-base'">{{ title }}</p>
    <p v-if="body" class="text-muted">{{ body }}</p>
    <div v-if="$slots.default" class="mt-2 flex flex-wrap justify-center gap-2"><slot /></div>
  </div>
</template>
