<script setup lang="ts">
import { computed } from "vue";
import { useNoteContext } from "@/lib/notes/markdown/context";
import { prepare, Renderer } from "@/lib/notes/markdown/render";
/** Table in the live preview. A click goes to the cell in the source. */
const props = defineProps<{ source: string }>();
const emit = defineEmits<{ edit: [at: number] }>();
const context = useNoteContext();
const doc = computed(() => prepare(props.source));
const Table = () => new Renderer(doc.value, context).blocks(doc.value.tree.topNode.getChildren("Table"));
function edit(e: MouseEvent) {
  const el = e.target as Element;
  if (el.closest("a, button, input")) return;
  const cell = el.closest<HTMLElement>("[data-cell]");
  emit("edit", Number(cell?.dataset.cell ?? 0));
}
</script>
<template><div class="md md-live-table" @mousedown.prevent @click="edit"><Table /></div></template>
