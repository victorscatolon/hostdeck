<script setup lang="ts">
import { computed, onMounted, ref, shallowReactive } from "vue";
import { useI18n } from "vue-i18n";
import VariableTable from "@/components/api/environments/VariableTable.vue";
import AuthEditor from "@/components/api/fields/AuthEditor.vue";
import ScriptsEditor from "@/components/api/fields/ScriptsEditor.vue";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import ApiError from "@/components/api/fields/ApiError.vue";
import UiField from "@/components/ui/UiField.vue";
import type { ApiFolder } from "@/ipc/bindings/ApiFolder";
import { apiFolderSave } from "@/ipc/commands";
import { inheritedAuth } from "@/lib/api/auth";
import { newApiAuth } from "@/lib/api/collections/defaults";
import { tidyVariables } from "@/lib/api/collections/variables";
import { useSubmit } from "@/lib/use-form";
import { useApi } from "@/stores/api";
import { useUi, type DialogMap } from "@/stores/ui";
const props = defineProps<DialogMap["apiFolder"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const api = useApi();
const ui = useUi();
const { busy, error, submit } = useSubmit();
const form: ApiFolder = shallowReactive({ ...props.value });
const before = JSON.stringify(form);
const PARTS = ["general", "variables", "auth", "scripts"] as const;
const part = ref<(typeof PARTS)[number]>("general");
const tabs = computed(() =>
  PARTS.map((id) => ({
    id,
    label: t(`api.shell.collection.part.${id}`),
    mark: id === "variables" ? form.variables.length || null : null,
    dot: (id === "auth" && form.auth.kind !== "inherit") || (id === "scripts" && !!(form.scripts.preRequest.trim() || form.scripts.test.trim())),
  })),
);
onMounted(() => void api.ensureTree(form.collectionId).catch(() => undefined));
const variables = computed(() => api.variablesFor(form.collectionId, form.id || form.parentId));
const inherited = computed(() => inheritedAuth(form.parentId, api.treeOf(form.collectionId)?.folders ?? [], api.collectionById.get(form.collectionId)?.auth ?? newApiAuth("none")));
const save = () =>
  form.name.trim() &&
  submit(async () => {
    await apiFolderSave({ ...form, name: form.name.trim(), variables: tidyVariables(form.variables) });
    await api.loadTree(form.collectionId);
    emit("close");
  });
const close = async () => (JSON.stringify(form) === before || (await ui.confirm({ title: t("api.shell.discardTitle"), confirmLabel: t("api.shell.discard"), danger: true }))) && emit("close");
</script>
<template>
  <UiDialog :title="t(value.id ? 'api.shell.folder.edit' : 'api.shell.folder.new')" :width="760" @close="close">
    <form id="api-folder" class="flex h-[440px] max-h-[60vh] flex-col gap-3" @submit.prevent="save">
      <SegmentedTabs v-model="part" :items="tabs" :label="t('api.shell.folder.edit')" />
      <div class="min-h-0 flex-1 overflow-y-auto">
        <div v-if="part === 'general'" class="flex flex-col gap-3">
          <UiField v-slot="{ id }" :label="t('common.name')"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" /></UiField>
          <UiField v-slot="{ id }" :label="t('api.shell.collection.description')" optional><textarea :id="id" v-model="form.description" rows="8" class="field" /></UiField>
        </div>
        <VariableTable v-else-if="part === 'variables'" v-model="form.variables" :label="t('api.shell.variables.title')" />
        <AuthEditor v-else-if="part === 'auth'" v-model="form.auth" :variables="variables" :inherited="inherited" />
        <div v-else class="h-full rounded-md border border-line"><ScriptsEditor level="folder" v-model="form.scripts" :variables="variables" /></div>
      </div>
      <ApiError v-if="error" :error="error" />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="close">{{ t("common.cancel") }}</button>
      <button type="submit" form="api-folder" class="btn btn-primary" :disabled="busy || !form.name.trim()">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
