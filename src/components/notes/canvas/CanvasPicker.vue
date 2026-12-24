<script setup lang="ts">
import { FileText, LayoutDashboard, Paperclip, Table2 } from "@lucide/vue";
import { computed, nextTick, ref, useId, watch } from "vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import { score } from "@/lib/fuzzy";
import type { VaultItem } from "@/lib/notes/canvas/files";

/** Chooses one note or attachment by name. */
const props = defineProps<{ title: string; items: VaultItem[] }>();
const emit = defineEmits<{ pick: [item: VaultItem]; close: [] }>();
const MAX = 100;
const query = ref("");
const at = ref(0);
const uid = useId();
const list = computed(() => {
  const q = query.value.trim();
  if (!q) return [...props.items].sort((a, b) => a.path.localeCompare(b.path)).slice(0, MAX);
  return props.items.map((item) => ({ item, s: score(q, item.path) })).filter((x) => x.s > 0).sort((a, b) => b.s - a.s).slice(0, MAX).map((x) => x.item);
});
watch(query, () => (at.value = 0));
const iconOf = (i: VaultItem) => (i.type === "file" ? Paperclip : i.note.format === "canvas" ? LayoutDashboard : i.note.format === "base" ? Table2 : FileText);
function onKey(e: KeyboardEvent) {
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    const n = list.value.length;
    if (n) at.value = (at.value + (e.key === "ArrowDown" ? 1 : n - 1)) % n;
    void nextTick(() => document.getElementById(`${uid}-${at.value}`)?.scrollIntoView({ block: "nearest" }));
  } else if (e.key === "Enter" && !e.isComposing && list.value[at.value]) {
    e.preventDefault();
    emit("pick", list.value[at.value]);
  }
}
</script>
<template>
  <UiDialog :title="title" :width="480" @close="emit('close')">
    <input v-model="query" type="text" class="field" role="combobox" aria-expanded="true" :aria-controls="uid" :aria-activedescendant="list.length ? `${uid}-${at}` : undefined" :placeholder="$t('notes.canvas.pickSearch')" :aria-label="$t('notes.canvas.pickSearch')" @keydown="onKey" />
    <ul :id="uid" role="listbox" :aria-label="title" class="mt-2 h-72 overflow-y-auto">
      <li v-for="(item, i) in list" :id="`${uid}-${i}`" :key="item.path" role="option" :aria-selected="i === at" class="flex h-7 items-center gap-2 rounded-md px-2" :class="i === at && 'bg-accent-soft'" @pointermove="at = i" @click="emit('pick', item)">
        <component :is="iconOf(item)" :size="14" class="shrink-0 text-muted" aria-hidden="true" /><span class="truncate">{{ item.path }}</span>
      </li>
      <li v-if="!list.length" role="presentation" class="px-2 py-2 text-muted">{{ $t(items.length ? "notes.canvas.pickEmpty" : "notes.canvas.pickNone") }}</li>
    </ul>
  </UiDialog>
</template>
