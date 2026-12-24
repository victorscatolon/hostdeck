<script setup lang="ts">
import { CloudDownload, Download, File as FileIcon, FileQuestion } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import ImageViewer from "@/components/notes/file/ImageViewer.vue";
import FileMedia from "@/components/notes/file/FileMedia.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import { formatBytes, formatDate } from "@/lib/format";
import type { PaneSpec } from "@/lib/layout";
import { mediaKind } from "@/lib/notes/canvas/media";
import { saveCopy } from "@/lib/notes/canvas/save-copy";
import { useNoteFileUrl } from "@/lib/notes/file-url";
import { useNotes } from "@/stores/notes";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "noteFile" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const notes = useNotes();
const file = computed(() => notes.fileById.get(props.pane.fileId));
const kind = computed(() => (file.value ? mediaKind(file.value) : "other"));
const { url, error, pending, retry } = useNoteFileUrl(() => (kind.value === "other" ? null : props.pane.fileId));
</script>
<template>
  <UiEmpty v-if="!file && notes.loaded" :icon="FileQuestion" :title="t('notes.canvas.file.missing')" />
  <div v-else-if="file" class="flex h-full flex-col">
    <Teleport defer :to="`#pane-tools-${leafId}`">
      <IconButton :icon="Download" :size="14" :label="t('notes.canvas.file.saveCopy')" :disabled="pending" @click="saveCopy(file)" />
    </Teleport>
    <UiEmpty v-if="pending" :icon="CloudDownload" :title="t('notes.canvas.file.pending')" :body="t('notes.canvas.file.pendingBody')" />
    <UiError v-else-if="error" :error="error" @retry="retry" />
    <UiEmpty v-else-if="kind === 'other'" :icon="FileIcon" :title="file.name" :body="t('notes.canvas.file.noPreview')">
      <dl class="grid w-full grid-cols-[auto_1fr] gap-x-4 gap-y-1">
        <dt class="text-muted">{{ t("notes.canvas.file.type") }}</dt><dd class="selectable font-mono text-xs [overflow-wrap:anywhere]">{{ file.mime || t("notes.canvas.file.unknownType") }}</dd>
        <dt class="text-muted">{{ t("notes.canvas.file.size") }}</dt><dd class="tabular-nums">{{ formatBytes(file.size) }}</dd>
        <dt class="text-muted">{{ t("notes.canvas.file.created") }}</dt><dd class="tabular-nums">{{ formatDate(file.createdAt) }}</dd>
      </dl>
      <button type="button" class="btn mt-2" @click="saveCopy(file)"><Download :size="13" aria-hidden="true" />{{ t("notes.canvas.file.saveCopy") }}</button>
    </UiEmpty>
    <p v-else-if="!url" class="flex items-center gap-2 p-4 text-muted"><UiSpinner />{{ t("notes.canvas.file.loading", { name: file.name }) }}</p>
    <ImageViewer v-else-if="kind === 'image'" :key="url" :url="url" :name="file.name" :size="file.size" />
    <FileMedia v-else :file="file" />
  </div>
</template>
