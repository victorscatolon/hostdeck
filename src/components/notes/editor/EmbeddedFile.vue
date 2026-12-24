<script setup lang="ts">
import { computed, ref, watch } from "vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { NoteFile } from "@/ipc/bindings/NoteFile";
import { mediaKind } from "@/lib/notes/canvas/media";
import { useNoteFileUrl } from "@/lib/notes/file-url";
import type { ImageSize } from "@/lib/notes/markdown/links";
/** Image, sound or video of the notebook in the middle of the text. */
const props = defineProps<{ file: NoteFile; alt: string; size: ImageSize | null }>();
const kind = computed(() => mediaKind(props.file));
const { url, error, pending, retry } = useNoteFileUrl(() => props.file.id);
const broken = ref(false);
watch(url, () => (broken.value = false));
const style = computed(() => props.size && { width: `${props.size.width}px`, height: props.size.height ? `${props.size.height}px` : undefined });
</script>
<template>
  <span v-if="error || broken" class="md-placeholder" role="note">
    <span class="min-w-0 flex-1"><span class="block truncate font-medium">{{ file.name }}</span><span class="block text-xs text-muted">{{ $t(pending ? "notes.editor.filePending" : "notes.editor.fileError") }}</span></span>
    <button v-if="error && !pending" type="button" class="btn" @click.stop="retry">{{ $t("common.retry") }}</button>
  </span>
  <span v-else-if="!url" class="md-placeholder" role="status"><UiSpinner /><span class="truncate text-muted">{{ file.name }}</span></span>
  <img v-else-if="kind === 'image'" class="md-image" :src="url" :alt="alt" :style="style" draggable="false" @error="broken = true" />
  <audio v-else-if="kind === 'audio'" class="md-audio" :src="url" controls :aria-label="alt" @error="broken = true" />
  <video v-else class="md-image" :src="url" controls :aria-label="alt" :style="style" @error="broken = true" />
</template>
