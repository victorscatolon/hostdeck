<script setup lang="ts">
import type { Component } from "vue";
import { vTip, type TipSide } from "@/lib/tooltip";
defineProps<{ icon: Component; label: string; combo?: string; size?: number; on?: boolean; side?: TipSide }>();
</script>
<template>
  <button v-tip="{ text: label, combo, side }" type="button" class="icon-btn" :aria-label="label" :data-on="on">
    <component :is="icon" :size="size ?? 15" :stroke-width="1.75" aria-hidden="true" />
  </button>
</template>
