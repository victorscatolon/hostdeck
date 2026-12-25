<script setup lang="ts">
import { ExternalLink, FileText, FileWarning, Globe, LayoutDashboard, Paperclip, Table2 } from "@lucide/vue";
import { computed, defineAsyncComponent } from "vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { VaultItem } from "@/lib/notes/canvas/files";
import { webUrl, type CanvasNode } from "@/lib/notes/canvas/model";
import { useNotePreview } from "@/lib/notes/canvas/preview";
import { useNoteFileUrl } from "@/lib/notes/file-url";
import FileMedia from "../file/FileMedia.vue";
import CanvasTextEditor from "./CanvasTextEditor.vue";

/** Content of a node. The board places it, selects it and draws the frame. */
const props = defineProps<{
  node: CanvasNode;
  item: VaultItem | null;
  /** Image of the background of a group. */
  background: VaultItem | null;
  canvasId: string;
  notebookId: string;
  /** Far away only the title is drawn. */
  detail: boolean;
  editing: boolean;
}>();
const emit = defineEmits<{ text: [text: string]; done: [refocus: boolean]; open: []; browse: [url: string] }>();
const MarkdownView = defineAsyncComponent(() => import("@/components/notes/editor/MarkdownView.vue"));
const BaseBlock = defineAsyncComponent(() => import("@/components/notes/base/BaseBlock.vue"));

const note = computed(() => (props.node.type === "file" && props.item?.type === "note" ? props.item.note : null));
const file = computed(() => (props.node.type === "file" && props.item?.type === "file" ? props.item.file : null));
const readable = computed(() => props.detail && note.value !== null && note.value.format !== "canvas");
const { body, error } = useNotePreview(() => (readable.value ? note.value!.id : null));
const picture = useNoteFileUrl(() => (props.node.type === "group" && props.background?.type === "file" && props.background.file.mime.startsWith("image/") ? props.background.file.id : null));
/** The object URL is ours, never text of the note. */
const pictureStyle = computed(() => {
  if (!picture.url.value) return undefined;
  const style = props.node.backgroundStyle;
  return { backgroundImage: `url("${picture.url.value}")`, backgroundSize: style === "repeat" ? "auto" : style === "ratio" ? "contain" : "cover", backgroundRepeat: style === "repeat" ? "repeat" : "no-repeat", backgroundPosition: "center" };
});

const url = computed(() => (props.node.type === "link" ? webUrl(props.node.url ?? "") : null));
const host = computed(() => (url.value ? new URL(url.value).host : ""));
const title = computed(() => {
  const n = props.node;
  if (n.type === "file") return `${note.value?.name ?? file.value?.name ?? n.file ?? ""}${n.subpath ?? ""}`;
  if (n.type === "link") return host.value || (n.url ?? "");
  return (n.text ?? "").split("\n").find((l) => l.trim())?.replace(/^[#>\-*\s]+/, "").slice(0, 120) ?? "";
});
const icon = computed(() => (note.value?.format === "canvas" ? LayoutDashboard : note.value?.format === "base" ? Table2 : note.value ? FileText : Paperclip));
</script>
<template>
  <div v-if="node.type === 'group'" class="size-full rounded-lg" :style="pictureStyle" />
  <CanvasTextEditor v-else-if="editing && node.type === 'text'" :text="node.text ?? ''" :label="$t('notes.canvas.cardText')" @change="emit('text', $event)" @done="emit('done', $event)" />
  <div v-else-if="!detail" class="far size-full overflow-hidden p-2 font-semibold [overflow-wrap:anywhere]">{{ title }}</div>
  <div v-else-if="node.type === 'text'" class="size-full overflow-auto px-3 py-2" data-scroll>
    <MarkdownView v-if="node.text" :body="node.text" :note-id="canvasId" :notebook-id="notebookId" compact />
  </div>
  <div v-else-if="node.type === 'link'" class="flex size-full flex-col gap-1.5 overflow-hidden p-3">
    <p class="flex items-center gap-2 font-semibold"><Globe :size="15" class="shrink-0 text-muted" aria-hidden="true" /><span class="truncate">{{ title }}</span></p>
    <p class="min-h-0 flex-1 overflow-hidden font-mono text-xs text-muted [overflow-wrap:anywhere]">{{ node.url }}</p>
    <button v-if="url" type="button" tabindex="-1" class="btn self-start" @click="emit('browse', url)"><ExternalLink :size="13" aria-hidden="true" />{{ $t("notes.canvas.openBrowser") }}</button>
    <p v-else class="text-xs text-danger">{{ $t("notes.canvas.linkInvalid") }}</p>
  </div>
  <div v-else-if="node.type === 'file'" class="flex size-full flex-col overflow-hidden">
    <div v-if="!item" class="flex items-start gap-2 p-3 text-muted"><FileWarning :size="15" class="mt-px shrink-0" aria-hidden="true" /><p class="min-w-0 [overflow-wrap:anywhere]">{{ $t("notes.canvas.missing", { path: node.file ?? "" }) }}</p></div>
    <template v-else>
      <header v-if="note" class="flex h-7 shrink-0 items-center gap-2 border-b border-line px-3 text-muted">
        <component :is="icon" :size="13" class="shrink-0" aria-hidden="true" />
        <button type="button" tabindex="-1" class="min-w-0 truncate font-semibold text-text hover:underline" @click="emit('open')">{{ title }}</button>
      </header>
      <div class="min-h-0 flex-1 overflow-auto" data-scroll>
        <FileMedia v-if="file" :file="file" compact />
        <p v-else-if="note?.format === 'canvas'" class="p-3 text-muted">{{ $t("notes.canvas.canvasFile") }}</p>
        <p v-else-if="error" class="p-3 text-danger">{{ $t(`errors.${error.code}.title`) }}</p>
        <p v-else-if="body === null" class="p-3 text-muted"><UiSpinner /></p>
        <BaseBlock v-else-if="note?.format === 'base'" :source="body" :notebook-id="notebookId" :note-id="note.id" />
        <div v-else class="px-3 py-2"><MarkdownView :body="body" :note-id="note!.id" :notebook-id="notebookId" :subpath="node.subpath" compact /></div>
      </div>
    </template>
  </div>
  <p v-else class="p-3 text-muted">{{ $t("notes.canvas.unsupported", { type: node.type }) }}</p>
</template>
<style scoped>
/* Keeps the title readable whatever the zoom. */
.far {
  font-size: calc(11px / var(--z));
  line-height: 1.25;
}
</style>
