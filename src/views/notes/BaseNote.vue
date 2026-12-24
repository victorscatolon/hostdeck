<script setup lang="ts">
import { CodeXml, SlidersHorizontal } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, ref } from "vue";
import { useI18n } from "vue-i18n";
import BaseBlock from "@/components/notes/base/BaseBlock.vue";
import BaseEditor from "@/components/notes/base/BaseEditor.vue";
import BaseSource from "@/components/notes/base/BaseSource.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { PaneSpec } from "@/lib/layout";
import { useNoteText } from "@/lib/notes/canvas/use-text";
import { useNotes } from "@/stores/notes";
import { useTabs } from "@/stores/tabs";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "note" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const notes = useNotes();
const source = ref("");
const view = ref(0);
const panel = ref<"view" | "source" | null>(null);
const box = ref<HTMLElement | null>(null);
const editor = ref<InstanceType<typeof BaseSource> | null>(null);
const { doc, loaded, set } = useNoteText(props.pane.noteId, (body) => (source.value = body));
const { error } = doc;
const meta = computed(() => notes.noteById.get(props.pane.noteId) ?? doc.meta.value);
function change(next: string) {
  source.value = next;
  set(next);
}
const toggle = (which: "view" | "source") => (panel.value = panel.value === which ? null : which);
const off = useTabs().register(props.leafId, {
  focus: () => (editor.value ? editor.value.focus() : box.value?.querySelector<HTMLElement>("[role=grid], [role=listbox]")?.focus()),
  find: () => {
    panel.value = "source";
    void nextTick(() => editor.value?.find());
  },
});
onBeforeUnmount(off);
</script>
<template>
  <UiError v-if="!loaded && error" :error="error" @retry="doc.reload()" />
  <p v-else-if="!loaded || !meta" class="flex items-center gap-2 p-4 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
  <div v-else ref="box" class="base-note h-full">
    <div class="flex h-full min-h-0" :class="panel === 'source' && 'flex-col'">
      <div class="min-h-0 min-w-0 flex-1">
        <BaseBlock v-model:view="view" fill :source="source" :notebook-id="meta.notebookId" :note-id="pane.noteId">
          <template #tools>
            <IconButton :icon="SlidersHorizontal" :size="14" :label="t('notes.base.configure')" :aria-pressed="panel === 'view'" @click="toggle('view')" />
            <IconButton :icon="CodeXml" :size="14" :label="t('notes.base.source')" :aria-pressed="panel === 'source'" @click="toggle('source')" />
          </template>
        </BaseBlock>
      </div>
      <aside v-if="panel === 'view'" class="w-[min(320px,60%)] shrink-0 overflow-y-auto border-l border-line bg-panel" :aria-label="t('notes.base.configure')">
        <BaseEditor v-model:view="view" :source="source" :notebook-id="meta.notebookId" @change="change" />
      </aside>
      <div v-else-if="panel === 'source'" class="h-1/2 shrink-0 border-t border-line">
        <BaseSource ref="editor" :source="source" :label="t('notes.base.sourceLabel')" @change="change" />
      </div>
    </div>
  </div>
</template>
