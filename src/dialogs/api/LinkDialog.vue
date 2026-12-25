<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiDialog from "@/components/ui/UiDialog.vue";
import ApiError from "@/components/api/fields/ApiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import { apiLinkCreate } from "@/ipc/commands";
import { useSubmit } from "@/lib/use-form";
import { useApi } from "@/stores/api";
import { useUi, type DialogMap } from "@/stores/ui";
/** Moves a collection of the vault to a folder. */
const props = defineProps<DialogMap["apiLink"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const api = useApi();
const { busy, error, submit } = useSubmit();
const path = ref("");
const name = computed(() => api.collectionById.get(props.collectionId)?.name ?? "");
async function pick() {
  const folder = await open({ directory: true, multiple: false, title: t("api.shell.link.create") });
  if (folder) path.value = folder;
}
const run = () =>
  path.value.trim() &&
  submit(async () => {
    api.keep(await apiLinkCreate(props.collectionId, path.value.trim()));
    await api.loadTree(props.collectionId);
    useUi().ok(t("api.shell.link.created", { name: name.value }));
    emit("close");
  });
</script>
<template>
  <UiDialog :title="t('api.shell.link.createTitle', { name })" :width="560" @close="emit('close')">
    <form id="api-link" class="flex flex-col gap-4" @submit.prevent="run">
      <ul class="flex list-disc flex-col gap-1 pl-4 text-muted marker:text-faint">
        <li>{{ t("api.shell.link.pointSource") }}</li>
        <li>{{ t("api.shell.link.pointGit") }}</li>
        <li>{{ t("api.shell.link.pointSecrets") }}</li>
      </ul>
      <UiField v-slot="{ id, describedby }" :label="t('api.shell.link.folder')" :hint="t('api.shell.link.folderHint')">
        <div class="flex gap-2"><input :id="id" v-model="path" type="text" class="field font-mono text-xs" spellcheck="false" :aria-describedby="describedby" /><button type="button" class="btn" @click="pick">{{ t("common.browse") }}</button></div>
      </UiField>
      <ApiError v-if="error" :error="error" />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="api-link" class="btn btn-primary" :disabled="busy || !path.trim()"><UiSpinner v-if="busy" />{{ t("api.shell.link.move") }}</button>
    </template>
  </UiDialog>
</template>
