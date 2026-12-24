<script setup lang="ts">
import { computed, nextTick, ref, useId, watch } from "vue";
import type { NoteGraph } from "@/ipc/bindings/NoteGraph";
import type { NoteGraphNode } from "@/ipc/bindings/NoteGraphNode";
import { formatNumber } from "@/lib/format";
import { includes } from "@/lib/fuzzy";
import { useVirtual } from "@/lib/notes/base/virtual";
import { GraphModel } from "@/lib/notes/graph/model";

/** The graph as text: every item with its number of links, reachable from the keyboard. */
const props = defineProps<{ graph: NoteGraph; label: string }>();
const emit = defineEmits<{ open: [node: NoteGraphNode, e: Event] }>();
const ROW = 28;
const uid = useId();
const query = ref("");
const at = ref(0);
const scroller = ref<HTMLElement | null>(null);
const rows = computed(() => {
  const { degree } = new GraphModel(props.graph);
  return props.graph.nodes
    .map((node, i) => ({ node, links: degree[i] }))
    .filter((r) => !query.value.trim() || includes(r.node.path || r.node.label, query.value))
    .sort((a, b) => b.links - a.links || a.node.label.localeCompare(b.node.label));
});
const { range, total, reveal } = useVirtual(scroller, () => rows.value.map(() => ROW));
const drawn = computed(() => rows.value.slice(...range.value).map((row, i) => ({ ...row, i: range.value[0] + i })));
watch(rows, (list) => (at.value = Math.min(at.value, Math.max(0, list.length - 1))));
function onKey(e: KeyboardEvent) {
  const last = rows.value.length - 1;
  if (last < 0) return;
  const page = Math.max(1, Math.floor((scroller.value?.clientHeight ?? 300) / ROW) - 1);
  if (e.key === "Enter") emit("open", rows.value[at.value].node, e);
  else {
    const to = { ArrowDown: at.value + 1, ArrowUp: at.value - 1, PageDown: at.value + page, PageUp: at.value - page, Home: 0, End: last }[e.key];
    if (to === undefined) return;
    at.value = Math.min(last, Math.max(0, to));
    void nextTick(() => reveal(at.value));
  }
  e.preventDefault();
}
</script>
<template>
  <div class="flex h-full flex-col">
    <div class="flex items-center gap-3 border-b border-line px-3 py-2"><input v-model="query" type="text" class="field max-w-72" :placeholder="$t('notes.canvas.graph.listSearch')" :aria-label="$t('notes.canvas.graph.listSearch')" @keydown.down.prevent="scroller?.focus()" /></div>
    <div aria-hidden="true" class="grid h-7 grid-cols-[minmax(0,1fr)_120px_64px] items-center gap-3 border-b border-line bg-panel px-3 font-semibold"><span>{{ $t("notes.canvas.graph.listName") }}</span><span>{{ $t("notes.canvas.graph.listKind") }}</span><span class="text-right">{{ $t("notes.canvas.graph.listLinks") }}</span></div>
    <div ref="scroller" class="min-h-0 flex-1 overflow-y-auto outline-offset-[-2px]" role="listbox" tabindex="0" :aria-label="label" :aria-activedescendant="rows.length ? `${uid}-${at}` : undefined" @keydown="onKey">
      <div class="relative" :style="{ height: `${total}px` }">
        <div v-for="{ node, links, i } in drawn" :id="`${uid}-${i}`" :key="i" role="option" :aria-selected="i === at" :aria-setsize="rows.length" :aria-posinset="i + 1" class="absolute left-0 grid h-7 w-full grid-cols-[minmax(0,1fr)_120px_64px] items-center gap-3 px-3" :class="i === at ? 'bg-accent-soft' : 'hover:bg-hover'" :style="{ transform: `translateY(${i * ROW}px)` }" @click="at = i; emit('open', node, $event)">
          <span class="truncate">{{ node.label }}<span v-if="node.path && node.path !== node.label" class="ml-2 text-faint">{{ node.path }}</span></span>
          <span class="truncate text-muted">{{ $t(`notes.canvas.graph.kinds.${node.kind}`) }}</span>
          <span class="text-right tabular-nums">{{ formatNumber(links) }}<span class="sr-only"> {{ $t("notes.canvas.graph.listLinks") }}</span></span>
        </div>
      </div>
    </div>
  </div>
</template>
