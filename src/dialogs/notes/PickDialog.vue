<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import { score } from "@/lib/fuzzy";
import type { DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["notesPick"]>();
const emit = defineEmits<{ close: [] }>();
const text = ref("");
const index = ref(0);
const list = ref<HTMLElement | null>(null);
const LIMIT = 200;
const results = computed(() => {
  if (!text.value.trim()) return props.items.slice(0, LIMIT);
  return props.items
    .map((item) => ({ item, s: score(text.value, item.label) }))
    .filter((x) => x.s > 0)
    .sort((a, b) => b.s - a.s)
    .slice(0, LIMIT)
    .map((x) => x.item);
});
watch(text, () => (index.value = 0));
watch(index, async () => {
  await nextTick();
  list.value?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
});
function answer(id: string | null) {
  emit("close");
  // After the dialog gives the focus back, so that the destination does not lose it.
  setTimeout(() => props.resolve(id), 0);
}
function onKey(e: KeyboardEvent) {
  const n = results.value.length;
  if (e.key === "ArrowDown") index.value = n ? (index.value + 1) % n : 0;
  else if (e.key === "ArrowUp") index.value = n ? (index.value - 1 + n) % n : 0;
  else if (e.key === "Enter") {
    if (n) answer(results.value[index.value].id);
  } else return;
  e.preventDefault();
}
</script>
<template>
  <UiDialog :title="title" :width="460" @close="answer(null)">
    <input
      v-model="text"
      type="text"
      role="combobox"
      aria-expanded="true"
      aria-controls="notes-pick"
      :aria-activedescendant="results.length ? `notes-pick-${index}` : undefined"
      class="field mb-2"
      :placeholder="$t('notes.shell.pick.filter')"
      :aria-label="$t('notes.shell.pick.filter')"
      @keydown="onKey"
    />
    <ul id="notes-pick" ref="list" role="listbox" :aria-label="title" class="h-[40vh] overflow-y-auto rounded-md border border-line p-1">
      <li
        v-for="(item, i) in results"
        :id="`notes-pick-${i}`"
        :key="item.id"
        role="option"
        :aria-selected="i === index"
        class="flex h-7 items-center gap-2 rounded-sm px-2"
        :class="i === index && 'bg-accent-soft'"
        @pointermove="index = i"
        @click="answer(item.id)"
      >
        <span class="min-w-0 flex-1 truncate">{{ item.label }}</span>
        <span v-if="item.detail" class="truncate text-xs text-muted">{{ item.detail }}</span>
      </li>
      <li v-if="!results.length" class="px-2 py-4 text-muted">{{ $t("notes.shell.pick.nothing") }}</li>
    </ul>
  </UiDialog>
</template>
