<script setup lang="ts">
import { Copy } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import CanvasBoard from "@/components/notes/canvas/CanvasBoard.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import { copyText } from "@/lib/clipboard";
import type { PaneSpec } from "@/lib/layout";
import { History } from "@/lib/notes/canvas/history";
import { parseCanvas, serializeCanvas, type CanvasDoc } from "@/lib/notes/canvas/model";
import { useNoteText } from "@/lib/notes/canvas/use-text";
import { useNotes } from "@/stores/notes";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "note" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const ui = useUi();
const notes = useNotes();
const board = ref<InstanceType<typeof CanvasBoard> | null>(null);
/** `null` when the text is not a canvas: then nothing here writes. */
const canvas = shallowRef<CanvasDoc | null>(null);
const invalid = ref<string | null>(null);
const source = ref("");
let history: History<CanvasDoc> | null = null;
const steps = ref({ undo: false, redo: false });

const { doc, loaded, set } = useNoteText(props.pane.noteId, (body) => {
  source.value = body;
  const parsed = parseCanvas(body);
  invalid.value = parsed.ok ? null : parsed.error;
  if (!parsed.ok) {
    canvas.value = history = null;
    return;
  }
  if (history) history.reset(parsed.doc);
  else history = new History(parsed.doc);
  show(false);
});
const { error } = doc;
function show(save = true) {
  if (!history) return;
  canvas.value = history.current;
  steps.value = { undo: history.canUndo, redo: history.canRedo };
  if (save) set(serializeCanvas(history.current));
}
function commit(next: CanvasDoc, merge: string | null) {
  history?.push(next, merge);
  show();
}
function undo() {
  history?.undo();
  show();
}
function redo() {
  history?.redo();
  show();
}
const meta = computed(() => notes.noteById.get(props.pane.noteId) ?? doc.meta.value);
const strays = computed(() => (canvas.value ? canvas.value.strayNodes.length + canvas.value.strayEdges.length : 0));
const copySource = () => copyText(source.value).catch(ui.fail);
const off = useTabs().register(props.leafId, { focus: () => board.value?.focus() });
watch(board, (b) => b && props.active && void nextTick(b.focus));
onBeforeUnmount(off);
</script>
<template>
  <div class="flex h-full flex-col">
    <UiError v-if="!loaded && error" :error="error" @retry="doc.reload()" />
    <p v-if="strays" class="border-b border-line bg-panel px-3 py-1.5 text-muted">{{ t("notes.canvas.stray", { n: strays }, strays) }}</p>
    <template v-if="invalid !== null">
      <div role="alert" class="flex items-center gap-3 border-b border-line bg-danger-soft px-3 py-2">
        <div class="min-w-0 flex-1"><p class="font-semibold">{{ t("notes.canvas.invalid") }}</p><p class="text-muted">{{ t("notes.canvas.invalidBody") }}</p><p class="mt-1 font-mono text-xs text-muted [overflow-wrap:anywhere]">{{ invalid }}</p></div>
        <button type="button" class="btn" @click="copySource"><Copy :size="13" aria-hidden="true" />{{ t("notes.canvas.copySource") }}</button>
      </div>
      <pre tabindex="0" class="min-h-0 flex-1 overflow-auto whitespace-pre-wrap p-3 font-mono text-xs [overflow-wrap:anywhere]">{{ source }}</pre>
    </template>
    <div v-else-if="canvas && meta" class="min-h-0 flex-1">
      <CanvasBoard ref="board" :doc="canvas" :canvas-id="pane.noteId" :notebook-id="meta.notebookId" :name="meta.name" :visible="visible" :can-undo="steps.undo" :can-redo="steps.redo" @commit="commit" @undo="undo" @redo="redo" />
    </div>
    <p v-else-if="!error" class="flex items-center gap-2 p-4 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
  </div>
</template>
