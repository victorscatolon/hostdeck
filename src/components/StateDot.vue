<script setup lang="ts">
import type { ConnectionState } from "@/ipc/bindings/ConnectionState";
/** Forma e preenchimento distinguem os estados, não só a cor. */
defineProps<{ state: ConnectionState["state"]; hideLabel?: boolean }>();
</script>
<template>
  <span class="inline-flex shrink-0 items-center" :title="$t(`conn.${state}`)">
    <span
      class="size-2 rounded-full"
      :class="{
        'bg-accent': state === 'connected',
        'border-[1.5px] border-edge': state === 'disconnected',
        'spinner border-[1.5px] border-accent border-t-transparent': state === 'connecting' || state === 'reconnecting',
      }"
    />
    <span v-if="!hideLabel" class="sr-only">{{ $t(`conn.${state}`) }}</span>
  </span>
</template>
