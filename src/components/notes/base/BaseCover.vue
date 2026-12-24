<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { notesResolve } from "@/ipc/commands";
import { parseCover } from "@/lib/notes/base/values";
import { useNoteFileUrl } from "@/lib/notes/file-url";
import { useNotes } from "@/stores/notes";

/** Cover of a card: an attachment of the notebook or a colour, never something from the web. */
const props = defineProps<{ cover: string | null; notebookId: string; from: string | null }>();
const notes = useNotes();
const cover = computed(() => (props.cover ? parseCover(props.cover) : null));
const target = computed(() => (cover.value?.type === "file" ? cover.value.target : null));
const fileId = ref<string | null>(null);
const broken = ref(false);
let turn = 0;
watch([target, () => notes.changes], async ([path]) => {
  const mine = ++turn;
  if (!path) return void (fileId.value = null);
  const [found] = await notesResolve(props.notebookId, props.from, [path]).catch(() => [null]);
  if (mine === turn) fileId.value = found?.item.type === "file" && notes.fileById.get(found.item.id)?.mime.startsWith("image/") ? found.item.id : null;
}, { immediate: true });
const { url } = useNoteFileUrl(fileId);
watch(url, () => (broken.value = false));
</script>
<template>
  <img v-if="url && !broken" :src="url" alt="" draggable="false" class="size-full object-cover" @error="broken = true" />
  <div v-else class="grid size-full place-items-center bg-panel p-2 text-center text-xs text-faint" :style="cover?.type === 'color' ? { background: cover.color } : undefined">{{ cover?.type === "remote" ? $t("notes.base.remoteCover") : "" }}</div>
</template>
