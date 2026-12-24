<script setup lang="ts">
import type { Environment } from "@/ipc/bindings/Environment";
defineProps<{ env: Environment }>();
</script>
<template>
  <span
    v-if="env !== 'none'"
    class="shrink-0 rounded-sm px-1 text-[10px] font-semibold uppercase leading-[15px] tracking-wide"
    :class="env === 'production' ? 'bg-prod-mark text-[#1f1300]' : 'border border-edge text-muted leading-[13px]'"
    >{{ $t(`env.short.${env}`) }}</span
  >
</template>
