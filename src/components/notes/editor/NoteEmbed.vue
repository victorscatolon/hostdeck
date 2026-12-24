<script setup lang="ts">
import { FileText, Paperclip, Shapes } from "@lucide/vue";
import { computed } from "vue";
import type { NoteTarget } from "@/ipc/bindings/NoteTarget";
import { MAX_DEPTH, useNoteContext } from "@/lib/notes/markdown/context";
import { imageSize, isImageName, targetLabel } from "@/lib/notes/markdown/links";
import { mediaKind } from "@/lib/notes/canvas/media";
import { useNotes } from "@/stores/notes";
import EmbeddedFile from "./EmbeddedFile.vue";
import EmbeddedNote from "./EmbeddedNote.vue";
import NoteLink from "./NoteLink.vue";

/** `![[target]]`: an image, a player, another note or part of it. */
const props = defineProps<{ target: string; label: string; alt?: string }>();
const context = useNoteContext();
const notes = useNotes();
const found = computed<NoteTarget | null | undefined>(() => context.links.get(props.target));
const file = computed(() => (found.value?.item.type === "file" ? notes.fileById.get(found.value.item.id) : undefined));
const note = computed(() => (found.value?.item.type === "note" ? notes.noteById.get(found.value.item.id) : undefined));
const size = computed(() => imageSize(props.label));
const inside = computed(() => !!note.value && (context.trail.includes(note.value.id) || context.trail.length >= MAX_DEPTH));
const text = computed(() => (size.value ? "" : props.label) || targetLabel(props.target));
</script>
<template>
  <EmbeddedFile v-if="file && mediaKind(file) !== 'other'" :file="file" :alt="alt || (size ? '' : label) || file.name" :size="size" />
  <span v-else-if="note && inside" class="md-placeholder"><FileText :size="16" class="shrink-0 text-faint" aria-hidden="true" /><span class="flex-1"><NoteLink :target="target">{{ text }}</NoteLink> <span class="text-xs text-muted">{{ $t("notes.editor.embedLoop") }}</span></span></span>
  <EmbeddedNote v-else-if="note && note.format !== 'canvas'" :key="note.format === 'base' ? target : note.id" :note="note" :target="target" :subpath="found?.subpath ?? null" :title="text" />
  <span v-else-if="file || note" class="md-placeholder md-card"><component :is="file ? Paperclip : Shapes" :size="16" class="shrink-0 text-faint" aria-hidden="true" /><NoteLink :target="target">{{ text }}</NoteLink></span>
  <span v-else-if="found === null" class="md-placeholder"><component :is="isImageName(target) ? Paperclip : FileText" :size="16" class="shrink-0 text-faint" aria-hidden="true" /><span class="flex-1"><NoteLink :target="target">{{ text }}</NoteLink> <span class="text-xs text-muted">{{ $t("notes.editor.embedMissing") }}</span></span></span>
</template>
