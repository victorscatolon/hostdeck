<script setup lang="ts">
import { ContextMenuContent, ContextMenuPortal, ContextMenuRoot, ContextMenuTrigger } from "reka-ui";
import MenuEntries from "./MenuEntries.vue";
import type { MenuItem } from "./types";
defineProps<{ items: MenuItem[]; disabled?: boolean }>();
</script>
<template>
  <ContextMenuRoot :modal="false">
    <ContextMenuTrigger as-child :disabled="disabled"><slot /></ContextMenuTrigger>
    <ContextMenuPortal>
      <ContextMenuContent class="menu" :collision-padding="8">
        <MenuEntries :items="items" context />
      </ContextMenuContent>
    </ContextMenuPortal>
  </ContextMenuRoot>
</template>
