<script setup lang="ts">
import { useNoteContext } from "@/lib/notes/markdown/context";
import BaseBlock from "@/components/notes/base/BaseBlock.vue";
/** ```base: a view over the notes, relative to the one that shows it. */
defineProps<{ source: string }>();
const context = useNoteContext();
</script>
<template><BaseBlock :source="source" :notebook-id="context.notebookId" :note-id="context.noteId" /></template>
