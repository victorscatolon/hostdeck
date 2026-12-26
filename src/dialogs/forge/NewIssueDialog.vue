<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import PickList from "@/components/boards/PickList.vue";
import ActionError from "@/components/forge/ActionError.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { NamedItem } from "@/ipc/bindings/NamedItem";
import { forgeCreateIssue, forgeProject } from "@/ipc/commands";
import { openIssue, searchLabels, searchPeople, searchProjects } from "@/lib/forge/projects";
import { newId } from "@/lib/layout";
import { useSubmit } from "@/lib/use-form";
import type { DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["forgeIssueNew"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const accountId = props.account.id;
const project = ref<NamedItem[]>(props.project ? [{ id: props.project, name: props.project }] : []);
const path = computed(() => project.value.at(0)?.id ?? "");
const title = ref("");
const body = ref("");
const labels = ref<NamedItem[]>([]);
const people = ref<NamedItem[]>([]);
const touched = ref(false);
watch(path, () => {
  labels.value = [];
  people.value = [];
});
const loadLabels = async (text: string, opId: string) => {
  const { labels: all } = await forgeProject(accountId, path.value, true, opId);
  return searchLabels(() => all)(text);
};
const required = (ok: boolean) => (touched.value && !ok ? t("form.required") : null);
let closed = false;
onBeforeUnmount(() => (closed = true));
const save = () => {
  touched.value = true;
  if (!path.value || !title.value.trim()) return;
  void submit(async () => {
    const issue = { project: path.value, title: title.value.trim(), body: body.value, labels: labels.value.map((l) => l.id), assignees: people.value.map((p) => p.id) };
    const made = await forgeCreateIssue(accountId, issue, newId());
    if (closed) return;
    openIssue(accountId, made, issue.title);
    emit("close");
  });
};
</script>
<template>
  <UiDialog :title="t('forge.newIssue.title')" :description="account.name" :width="600" @close="emit('close')">
    <form id="forge-issue-new" class="flex flex-col gap-3" novalidate @submit.prevent="save">
      <UiField v-if="!props.project" v-slot="{ id, invalid }" :label="t('forge.newPull.project')" :error="required(!!path)"><PickList :id="id" v-model="project" :label="t('forge.newPull.project')" :load="searchProjects(accountId)" :invalid="invalid" /></UiField>
      <UiField v-slot="{ id, invalid }" :label="t('forge.newPull.name')" :error="required(!!title.trim())"><input :id="id" v-model="title" autofocus type="text" class="field" autocomplete="off" :aria-invalid="invalid" /></UiField>
      <UiField v-slot="{ id, describedby }" :label="t('forge.newPull.body')" optional :hint="t('forge.newPull.markdown')"><textarea :id="id" v-model="body" class="field resize-y" rows="7" :aria-describedby="describedby" /></UiField>
      <div class="grid grid-cols-2 gap-x-4">
        <UiField v-slot="{ id }" :label="t('forge.issue.assignees')" optional><PickList :id="id" :key="path" v-model="people" many :label="t('forge.issue.assignees')" :placeholder="t('forge.issue.nobody')" :load="searchPeople(accountId, path)" :disabled="!path" /></UiField>
        <UiField v-slot="{ id }" :label="t('forge.issue.labels')" optional><PickList :id="id" :key="path" v-model="labels" many :label="t('forge.issue.labels')" :placeholder="t('forge.issue.noLabels')" :load="loadLabels" :disabled="!path" /></UiField>
      </div>
      <ActionError v-if="error" :error="error" creating />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="forge-issue-new" class="btn btn-primary" :disabled="busy"><UiSpinner v-if="busy" />{{ t("forge.newIssue.create") }}</button>
    </template>
  </UiDialog>
</template>
