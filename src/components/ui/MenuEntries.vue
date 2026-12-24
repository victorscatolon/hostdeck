<script setup lang="ts">
import { Check } from "@lucide/vue";
import { ContextMenuItem, ContextMenuSeparator, DropdownMenuItem, DropdownMenuSeparator } from "reka-ui";
import { computed } from "vue";
import type { MenuItem } from "./types";
const props = defineProps<{ items: MenuItem[]; context?: boolean }>();
const Item = computed(() => (props.context ? ContextMenuItem : DropdownMenuItem));
const Separator = computed(() => (props.context ? ContextMenuSeparator : DropdownMenuSeparator));
const hasIcons = computed(() => props.items.some((i) => i.icon ?? i.checked !== undefined));
</script>
<template>
  <template v-for="(item, i) in items" :key="i">
    <component :is="Separator" v-if="item.separator" class="mx-1 my-1 h-px bg-line" />
    <component
      :is="Item"
      v-else
      class="menu-item"
      :class="item.danger && 'text-danger'"
      :disabled="item.disabled"
      @select="item.run?.()"
    >
      <span v-if="hasIcons" class="grid w-4 place-items-center" :class="!item.danger && 'text-muted'" aria-hidden="true">
        <Check v-if="item.checked" :size="14" />
        <component :is="item.icon" v-else-if="item.icon" :size="14" :stroke-width="1.75" />
      </span>
      <span class="flex-1 truncate">{{ item.label }}</span>
      <span v-if="item.shortcut" class="kbd pl-4">{{ item.shortcut }}</span>
    </component>
  </template>
</template>
