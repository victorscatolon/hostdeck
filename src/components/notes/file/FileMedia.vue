<script setup lang="ts">
import { File as FileIcon } from "@lucide/vue";
import { computed, ref, watch } from "vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { NoteFile } from "@/ipc/bindings/NoteFile";
import { formatBytes } from "@/lib/format";
import { useNoteFileUrl } from "@/lib/notes/file-url";
import { mediaKind } from "@/lib/notes/canvas/media";

/** An attachment inside its box: image, player, or name and size. */
const props = defineProps<{ file: NoteFile; compact?: boolean }>();
const kind = computed(() => mediaKind(props.file));
const { url, error, pending, retry } = useNoteFileUrl(() => (kind.value === "other" ? null : props.file.id));
const broken = ref(false);
watch(url, () => (broken.value = false));
</script>
<template>
  <div class="grid size-full min-h-0 place-items-center overflow-hidden">
    <div v-if="kind === 'other' || broken || pending" class="flex max-w-full flex-col items-center gap-1 p-3 text-center">
      <FileIcon :size="22" :stroke-width="1.5" class="text-faint" aria-hidden="true" />
      <p class="max-w-full truncate font-semibold">{{ file.name }}</p>
      <p class="text-xs text-muted">{{ pending ? $t("notes.canvas.file.pending") : broken ? $t("notes.canvas.file.cannotPlay") : formatBytes(file.size) }}</p>
    </div>
    <UiError v-else-if="error" :error="error" :inline="compact" @retry="retry" />
    <p v-else-if="!url" class="p-3 text-muted" role="status"><UiSpinner /><span class="sr-only">{{ $t("notes.canvas.file.loading", { name: file.name }) }}</span></p>
    <img v-else-if="kind === 'image'" :src="url" :alt="file.name" draggable="false" class="size-full object-contain" @error="broken = true" />
    <audio v-else-if="kind === 'audio'" :src="url" controls :aria-label="file.name" class="w-full max-w-xl px-3" @error="broken = true" />
    <video v-else :src="url" controls :aria-label="file.name" class="size-full object-contain" @error="broken = true" />
  </div>
</template>
