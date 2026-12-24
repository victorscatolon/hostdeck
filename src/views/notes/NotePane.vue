<script setup lang="ts">
import { FileQuestionMark, PanelRight, Undo2 } from "@lucide/vue";
import { computed, onBeforeUnmount, ref } from "vue";
import NoteFrame from "@/components/notes/inspector/NoteFrame.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import { displayCombo } from "@/lib/combo";
import type { PaneSpec } from "@/lib/layout";
import { mayCloseNote, restoreItems } from "@/lib/notes/actions";
import { useKeymap } from "@/stores/keymap";
import { useNotes } from "@/stores/notes";
import { useTabs } from "@/stores/tabs";
import { useVault } from "@/stores/vault";

/** What every note has, whatever its format: closing guard, conflict notice and details at the side. */
const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "note" }>; visible: boolean; active: boolean }>();
const notes = useNotes();
const vault = useVault();
const keymap = useKeymap();
const meta = computed(() => notes.noteById.get(props.pane.noteId));

const INSPECTOR = "notes.inspector";
const inspector = ref(localStorage.getItem(INSPECTOR) === "1");
function inspect() {
  inspector.value = !inspector.value;
  localStorage.setItem(INSPECTOR, inspector.value ? "1" : "0");
}
onBeforeUnmount(useTabs().register(props.leafId, { canClose: (closing) => mayCloseNote(props.pane.noteId, closing), inspect }));
</script>
<template>
  <!-- With the vault locked nothing keeps the text on the screen or in an editor's history. -->
  <template v-if="vault.ready">
    <template v-if="meta && meta.trashedAt === null">
      <NoteFrame :key="pane.noteId" :leaf-id="leafId" :pane="pane" :format="meta.format" :visible="visible" :active="active" :inspector="inspector" />
      <Teleport defer :to="`#pane-tools-${leafId}`">
        <IconButton class="order-last" :icon="PanelRight" :size="14" :label="$t('notes.shell.pane.inspector')" :combo="displayCombo(keymap.combos.toggleInspector)" :aria-expanded="inspector" :on="inspector" @click="inspect" />
      </Teleport>
    </template>
    <UiEmpty v-else-if="notes.loaded" :icon="FileQuestionMark" :title="$t('notes.shell.missing')" :body="$t('notes.shell.missingBody')">
      <button v-if="meta" type="button" class="btn" @click="restoreItems([{ type: 'note', id: meta.id }])"><Undo2 :size="14" aria-hidden="true" />{{ $t("notes.shell.trash.restore") }}</button>
    </UiEmpty>
  </template>
</template>
