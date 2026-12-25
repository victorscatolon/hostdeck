<script setup lang="ts" generic="K extends string">
/** Tabs inside a panel, moved with the arrows. */
const model = defineModel<K>({ required: true });
const props = defineProps<{ items: { id: K; label: string; mark?: string | number | null; dot?: boolean }[]; label: string; panel?: string }>();
function onKey(e: KeyboardEvent) {
  const at = props.items.findIndex((i) => i.id === model.value);
  const n = props.items.length;
  const to = e.key === "ArrowRight" ? (at + 1) % n : e.key === "ArrowLeft" ? (at - 1 + n) % n : e.key === "Home" ? 0 : e.key === "End" ? n - 1 : -1;
  if (to < 0) return;
  e.preventDefault();
  model.value = props.items[to].id;
  (e.currentTarget as HTMLElement).querySelectorAll<HTMLElement>("[role=tab]")[to]?.focus();
}
</script>
<template>
  <div role="tablist" :aria-label="label" class="flex min-w-0 items-center gap-0.5 overflow-x-auto [scrollbar-width:none]" @keydown="onKey">
    <button v-for="i in items" :key="i.id" type="button" role="tab" :aria-selected="i.id === model" :aria-controls="panel" :tabindex="i.id === model ? 0 : -1" class="flex h-6 shrink-0 items-center gap-1 rounded-sm px-2 text-xs text-muted hover:bg-hover focus-visible:-outline-offset-2 aria-selected:bg-accent-soft aria-selected:font-semibold aria-selected:text-text" @click="model = i.id">
      {{ i.label }}<span v-if="i.mark" class="font-normal tabular-nums text-muted">{{ i.mark }}</span><span v-else-if="i.dot" class="size-1.5 rounded-full bg-accent" aria-hidden="true" />
    </button>
  </div>
</template>
