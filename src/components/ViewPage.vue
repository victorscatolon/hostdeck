<script setup lang="ts">
/**
 * Layout of every page: a tool bar with what the page is (or its search) on the left and the actions on
 * the right, and the content below. An empty page has only the empty state, which carries the actions.
 */
withDefaults(defineProps<{
  title: string;
  /** Said in the tool bar when there is no `start`. */
  body?: string;
  /** `text` keeps forms and settings in a readable column; lists use the whole width, like the tool bar. */
  layout?: "list" | "text";
  /** The content scrolls by itself and goes up to the edges. */
  flush?: boolean;
  empty?: boolean;
}>(), { body: undefined, layout: "list" });
</script>
<template>
  <div class="@container flex h-full min-h-0 flex-col">
    <!-- The pane header already shows the title; here it is only for screen readers. -->
    <h1 class="sr-only">{{ title }}</h1>
    <div v-if="empty" class="min-h-0 flex-1 overflow-y-auto"><slot name="empty" /></div>
    <template v-else>
      <header v-if="body || $slots.start || $slots.actions" class="flex min-h-[45px] shrink-0 flex-wrap items-center gap-x-3 gap-y-2 border-b border-line px-4 py-2">
        <slot name="start"><p class="min-w-60 max-w-[110ch] flex-1 text-pretty text-muted">{{ body }}</p></slot>
        <div v-if="$slots.actions" class="ml-auto flex flex-wrap items-center gap-2"><slot name="actions" /></div>
      </header>
      <slot v-if="flush" />
      <div v-else class="min-h-0 flex-1 overflow-y-auto">
        <div class="px-4 pb-12 pt-4" :class="layout === 'text' && 'mx-auto max-w-[760px]'"><slot /></div>
      </div>
    </template>
  </div>
</template>
