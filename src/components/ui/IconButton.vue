<script setup lang="ts">
import type { Component } from "vue";
defineProps<{ icon: Component; label: string; combo?: string; size?: number; on?: boolean }>();
</script>
<template>
  <button type="button" class="icon-btn" :aria-label="label" :title="combo ? `${label} (${combo})` : label" :data-on="on">
    <component :is="icon" :size="size ?? 15" :stroke-width="1.75" aria-hidden="true" />
  </button>
</template>
