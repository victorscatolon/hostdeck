<script setup lang="ts">
import { Copy, FolderOpen } from "@lucide/vue";
import { open } from "@tauri-apps/plugin-dialog";
import { ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import { boardBranch } from "@/ipc/commands";
import { openLocalTerminal } from "@/lib/actions";
import { branchName, folderOf, projectOf, rememberFolder } from "@/lib/boards/branch";
import { copyText } from "@/lib/clipboard";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import { usePrefs } from "@/stores/prefs";
import { useUi, type DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["boardBranch"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const ui = useUi();
const { busy, error, submit } = useSubmit();
const tool = useEntities().lists.boardAccount.find((a) => a.id === props.accountId)?.tool;
const project = projectOf(tool, props.boardId, props.card);
const name = ref(branchName(usePrefs().value.boardBranch, props.card));
const folder = ref(folderOf(props.accountId, project));
/** Files with changes that stopped it. */
const dirty = ref(0);

async function choose() {
  try {
    const chosen = await open({ directory: true, defaultPath: folder.value ?? undefined, title: t("boards.branch.choose") });
    if (!chosen) return;
    folder.value = chosen;
    dirty.value = 0;
  } catch (e) {
    ui.fail(e);
  }
}
const copy = () => void copyText(name.value.trim()).then(() => ui.ok(t("boards.card.copied")), ui.fail);
const start = () => {
  const at = folder.value;
  const branch = name.value.trim();
  if (!at || !branch) return;
  dirty.value = 0;
  void submit(async () => {
    const done = await boardBranch(at, branch);
    rememberFolder(props.accountId, project, at);
    if (done.type === "dirty") return void (dirty.value = done.files);
    ui.ok(t(`boards.branch.${done.type}`), branch);
    emit("close");
    openLocalTerminal(null, at);
  });
};
</script>
<template>
  <UiDialog :title="t('boards.branch.title', { card: card.key || card.title })" @close="emit('close')">
    <form id="branch-form" class="flex flex-col gap-4" @submit.prevent="start">
      <UiField v-slot="{ id }" :label="t('boards.branch.name')"><span class="flex gap-1"><input :id="id" v-model="name" type="text" class="field font-mono" spellcheck="false" autocomplete="off" /><IconButton :icon="Copy" :size="14" :disabled="!name.trim()" :label="t('boards.branch.copy')" @click="copy" /></span></UiField>
      <UiField v-slot="{ id }" :label="t('boards.branch.folder')" :hint="t('boards.branch.folderHint')"><span class="flex items-center gap-2"><span class="selectable min-w-0 flex-1 truncate font-mono text-xs" :class="!folder && 'text-muted'">{{ folder ?? t("boards.branch.noFolder") }}</span><button :id="id" type="button" class="btn shrink-0" @click="choose"><FolderOpen :size="14" aria-hidden="true" />{{ t("boards.branch.choose") }}</button></span></UiField>
      <p v-if="dirty" role="alert" class="rounded-md bg-danger-soft px-3 py-2">{{ t("boards.branch.dirty", { n: dirty }, dirty) }}</p>
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="branch-form" class="btn btn-primary" :disabled="busy || !folder || !name.trim()">{{ t("boards.branch.start") }}</button>
    </template>
  </UiDialog>
</template>
