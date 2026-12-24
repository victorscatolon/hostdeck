<script setup lang="ts">
import { computed, defineAsyncComponent, type Component } from "vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import type { NoteFormat } from "@/ipc/bindings/NoteFormat";
import type { PaneSpec } from "@/lib/layout";
import { useNotes } from "@/stores/notes";

/** Chooses the view by the format of the note. */
const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "note" }>; visible: boolean; active: boolean }>();
const notes = useNotes();
const VIEWS: Record<NoteFormat, Component> = {
  markdown: defineAsyncComponent(() => import("./MarkdownNote.vue")),
  canvas: defineAsyncComponent(() => import("./CanvasNote.vue")),
  base: defineAsyncComponent(() => import("./BaseNote.vue")),
};
const meta = computed(() => notes.noteById.get(props.pane.noteId));
</script>
<template>
  <component :is="VIEWS[meta.format]" v-if="meta" :key="pane.noteId" :leaf-id="leafId" :pane="pane" :visible="visible" :active="active" />
  <UiEmpty v-else-if="notes.loaded" :title="$t('notes.shell.missing')" />
</template>
