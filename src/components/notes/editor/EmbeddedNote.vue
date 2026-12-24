<script setup lang="ts">
import { ArrowUpRight } from "@lucide/vue";
import { computed, defineAsyncComponent, onBeforeUnmount } from "vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import { BaseFile } from "@/lib/notes/base/edit";
import { openNoteDoc } from "@/lib/notes/doc";
import { useNoteContext } from "@/lib/notes/markdown/context";
import { splitTarget } from "@/lib/notes/markdown/links";
import { followLink, splitOf } from "@/lib/notes/markdown/open";

/** Another note, or part of it, or a base, with the text not saved yet if it is open. */
const props = defineProps<{ note: NoteMeta; target: string; subpath: string | null; title: string }>();
// The view draws embeds: the import has to wait because one needs the other.
const MarkdownView = defineAsyncComponent(() => import("./MarkdownView.vue"));
const BaseBlock = defineAsyncComponent(() => import("@/components/notes/base/BaseBlock.vue"));
const context = useNoteContext();
const doc = openNoteDoc(props.note.id);
onBeforeUnmount(() => doc.release());
const { body, status, error } = doc;
const trail = computed(() => [...context.trail, props.note.id]);
/** `![[Tasks.base#By area]]`; a name that is not there shows the first view. */
const baseView = computed(() => {
  const name = splitTarget(props.target).subpath.slice(1);
  return BaseFile.parse(body.value)?.views.find((v) => v.name === name)?.name;
});
const open = (e: Event) => void followLink({ type: "note", target: props.target }, context.notebookId, context.noteId, splitOf(e));
</script>
<template>
  <div class="md-embed">
    <div class="md-embed-title"><span class="min-w-0 flex-1 truncate">{{ title }}</span><IconButton class="size-[22px]!" :icon="ArrowUpRight" :size="13" :label="$t('notes.editor.openNote', { name: note.name })" @click.stop="open" /></div>
    <p v-if="error && !body" class="text-muted">{{ $t(`errors.${error.code}.title`) }}</p>
    <p v-else-if="status === 'loading'" class="text-muted" role="status"><UiSpinner /></p>
    <BaseBlock v-else-if="note.format === 'base'" :source="body" :notebook-id="note.notebookId" :note-id="context.noteId" :initial-view="baseView" />
    <MarkdownView v-else :body="body" :note-id="note.id" :notebook-id="note.notebookId" :subpath="subpath" :trail="trail" embedded />
  </div>
</template>
