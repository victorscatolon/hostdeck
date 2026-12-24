<script setup lang="ts">
import { computed } from "vue";
import { useNoteContext } from "@/lib/notes/markdown/context";
import { followLink, splitOf } from "@/lib/notes/markdown/open";
/** Link to a note or file of the notebook. `data-target` is what the hover preview reads. */
const props = defineProps<{ target: string; title?: string }>();
const note = useNoteContext();
const found = computed(() => note.links.get(props.target));
function open(e: Event) {
  if (props.target.startsWith("#") && note.goTo) return note.goTo(props.target);
  void followLink({ type: "note", target: props.target }, note.notebookId, note.noteId, splitOf(e));
}
</script>
<template>
  <a
    role="link" tabindex="0" class="md-link" :class="found === null && 'md-unresolved'" :data-target="target" :data-from="note.noteId ?? undefined"
    :title="found === null ? $t('notes.editor.createNote') : title" @click.prevent.stop="open" @keydown.enter.prevent.stop="open"
  ><slot /></a>
</template>
