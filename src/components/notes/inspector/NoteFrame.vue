<script setup lang="ts">
import { TriangleAlert } from "@lucide/vue";
import { computed, defineAsyncComponent, onBeforeUnmount, ref, type Component } from "vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import type { NoteFormat } from "@/ipc/bindings/NoteFormat";
import type { PaneSpec } from "@/lib/layout";
import { openNoteDoc } from "@/lib/notes/doc";
import { useUi } from "@/stores/ui";
import NoteInspector from "./NoteInspector.vue";
import TextDiff from "./TextDiff.vue";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "note" }>; format: NoteFormat; visible: boolean; active: boolean; inspector: boolean }>();
const VIEWS: Record<NoteFormat, Component> = {
  markdown: defineAsyncComponent(() => import("@/views/notes/MarkdownNote.vue")),
  canvas: defineAsyncComponent(() => import("@/views/notes/CanvasNote.vue")),
  base: defineAsyncComponent(() => import("@/views/notes/BaseNote.vue")),
};
const doc = openNoteDoc(props.pane.noteId);
onBeforeUnmount(() => doc.release());
const { status, error, theirs, body, meta } = doc;
const comparing = ref(false);
const loadFailed = computed(() => !!error.value && !meta.value);
async function resolve(keep: "mine" | "theirs") {
  comparing.value = false;
  await doc.resolve(keep).catch(useUi().fail);
}
</script>
<template>
  <div class="absolute inset-0 flex min-w-0">
    <div class="flex min-w-0 flex-1 flex-col">
      <div v-if="status === 'conflict'" role="alert" class="flex shrink-0 flex-wrap items-center gap-2 border-b border-line bg-danger-soft px-3 py-1.5">
        <TriangleAlert :size="15" class="shrink-0 text-danger" aria-hidden="true" />
        <span class="min-w-48 flex-1">{{ $t("notes.shell.pane.conflict") }}</span>
        <button type="button" class="btn" @click="comparing = true">{{ $t("notes.shell.pane.compare") }}</button>
        <button type="button" class="btn" @click="resolve('theirs')">{{ $t("notes.shell.pane.useTheirs") }}</button>
        <button type="button" class="btn" @click="resolve('mine')">{{ $t("notes.shell.pane.keepMine") }}</button>
      </div>
      <div v-else-if="error && !loadFailed" role="alert" class="flex shrink-0 items-center gap-2 border-b border-line bg-danger-soft px-3 py-1.5">
        <TriangleAlert :size="15" class="shrink-0 text-danger" aria-hidden="true" />
        <span class="min-w-0 flex-1">{{ $t("notes.shell.pane.error") }} <span class="text-muted">{{ $t(`errors.${error.code}.title`) }}</span></span>
        <button type="button" class="btn" @click="doc.flush()">{{ $t("common.retry") }}</button>
      </div>
      <UiError v-if="loadFailed && error" :error="error" @retry="doc.reload()" />
      <div v-show="!loadFailed" class="relative min-h-0 flex-1">
        <component :is="VIEWS[format]" :leaf-id="leafId" :pane="pane" :visible="visible" :active="active" />
      </div>
    </div>
    <NoteInspector v-if="inspector && meta" :leaf-id="leafId" :doc="doc" :visible="visible" />
    <UiDialog v-if="comparing && theirs !== null" :title="$t('notes.shell.pane.compare')" :description="$t('notes.shell.pane.conflict')" :width="1000" @close="comparing = false">
      <div class="h-[56vh] overflow-y-auto rounded-md border border-line">
        <TextDiff split :old="theirs" :now="body" :old-label="$t('notes.shell.pane.theirs')" :now-label="$t('notes.shell.pane.mine')" />
      </div>
      <template #footer>
        <button type="button" class="btn" @click="resolve('theirs')">{{ $t("notes.shell.pane.useTheirs") }}</button>
        <button type="button" class="btn" @click="resolve('mine')">{{ $t("notes.shell.pane.keepMine") }}</button>
      </template>
    </UiDialog>
  </div>
</template>
