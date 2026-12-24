<script setup lang="ts">
import { DropdownMenuContent, DropdownMenuPortal, DropdownMenuRoot, DropdownMenuTrigger } from "reka-ui";
import MenuEntries from "./MenuEntries.vue";
import type { MenuItem } from "./types";
defineProps<{ items: MenuItem[]; align?: "start" | "end" }>();
</script>
<template>
  <DropdownMenuRoot :modal="false">
    <DropdownMenuTrigger as-child><slot /></DropdownMenuTrigger>
    <DropdownMenuPortal>
      <DropdownMenuContent class="menu" :align="align ?? 'start'" :side-offset="4" :collision-padding="8">
        <MenuEntries :items="items" />
      </DropdownMenuContent>
    </DropdownMenuPortal>
  </DropdownMenuRoot>
</template>
