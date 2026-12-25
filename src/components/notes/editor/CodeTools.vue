<script setup lang="ts">
import { Braces, Check, Copy, Database, Play } from "@lucide/vue";
import { computed, ref } from "vue";
import IconButton from "@/components/ui/IconButton.vue";
import { copyText } from "@/lib/clipboard";
import { useNoteContext } from "@/lib/notes/markdown/context";
import { fenceLanguage, isHttp, isShell, isSql } from "@/lib/notes/markdown/languages";
import { runHttpBlock, runShellBlock, runSqlBlock } from "@/lib/notes/markdown/run";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";
/** Buttons of a code block. */
const props = defineProps<{ info: string; code: () => string }>();
const { noteId } = useNoteContext();
const notes = useNotes();
const copied = ref(false);
const from = computed(() => (noteId && notes.noteById.get(noteId)?.name) || "");
async function copy() {
  try {
    await copyText(props.code());
    copied.value = true;
    setTimeout(() => (copied.value = false), 1500);
  } catch (e) {
    useUi().fail(e);
  }
}
</script>
<template>
  <span class="md-code-tools">
    <span v-if="info" class="text-2xs text-faint">{{ fenceLanguage(info) }}</span>
    <IconButton v-if="isShell(info)" class="size-[22px]!" :icon="Play" :size="13" :label="$t('notes.editor.runShell')" @click="runShellBlock(code(), from)" />
    <IconButton v-if="isSql(info)" class="size-[22px]!" :icon="Database" :size="13" :label="$t('notes.editor.runSql')" @click="runSqlBlock(code(), from)" />
    <IconButton v-if="isHttp(info)" class="size-[22px]!" :icon="Braces" :size="13" :label="$t('api.shell.note.run')" @click="runHttpBlock(code())" />
    <IconButton class="size-[22px]!" :icon="copied ? Check : Copy" :size="13" :label="$t(copied ? 'notes.editor.copied' : 'common.copy')" @click="copy" />
  </span>
</template>
