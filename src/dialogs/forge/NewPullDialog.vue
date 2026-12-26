<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import PickList from "@/components/boards/PickList.vue";
import ActionError from "@/components/forge/ActionError.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ForgeCapabilities } from "@/ipc/bindings/ForgeCapabilities";
import type { NamedItem } from "@/ipc/bindings/NamedItem";
import { forgeCapabilities, forgeCreatePull, forgeProject } from "@/ipc/commands";
import { useLoad } from "@/lib/forge/load";
import { likelyFirst, searchBranches, searchPeople, searchProjects, titleFrom } from "@/lib/forge/projects";
import { openPull } from "@/lib/forge/pulls";
import { newId } from "@/lib/layout";
import { useSubmit } from "@/lib/use-form";
import { useForge } from "@/stores/forge";
import { useUi, type DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["forgePullNew"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const ui = useUi();
const { busy, error, submit } = useSubmit();
const accountId = props.account.id;
const able = ref<ForgeCapabilities | null>(null);
forgeCapabilities(props.account.kind).then((c) => (able.value = c), () => undefined);

const one = (name: string | undefined): NamedItem[] => (name ? [{ id: name, name }] : []);
const project = ref(one(props.project));
const path = computed(() => project.value.at(0)?.id ?? "");
const source = ref(one(props.branch));
const target = ref<NamedItem[]>([]);
const reviewers = ref<NamedItem[]>([]);
const title = ref(titleFrom(props.branch ?? ""));
const body = ref("");
const draft = ref(false);
const removeBranch = ref(false);
const touched = ref(false);

/** Of the project: where it goes to and how the description starts. */
const { data: detail, error: detailError, load, reset } = useLoad((connect, opId) => forgeProject(accountId, path.value, connect, opId));
let template = "";
watch(detail, (found) => {
  if (!found) return;
  if (!target.value.length) target.value = one(found.project.defaultBranch);
  // What was already written stays.
  if (body.value === template) body.value = found.template;
  template = found.template;
  removeBranch.value = found.removeBranch;
});
if (path.value) void load();
watch(path, (now) => {
  source.value = [];
  target.value = [];
  reviewers.value = [];
  reset();
  if (now) void load();
});
/** The title follows the branch until someone writes one. */
watch(source, (now, before) => {
  if (title.value === titleFrom(before.at(0)?.name ?? "")) title.value = titleFrom(now.at(0)?.name ?? "");
});
const same = computed(() => !!source.value.length && source.value.at(0)?.id === target.value.at(0)?.id);
const required = (ok: boolean) => (touched.value && !ok ? t("form.required") : null);
const valid = computed(() => !!path.value && !!source.value.length && !!target.value.length && !same.value && !!title.value.trim());
let closed = false;
onBeforeUnmount(() => (closed = true));
const save = () => {
  touched.value = true;
  if (!valid.value) return;
  void submit(async () => {
    const pull = {
      project: path.value, sourceBranch: source.value[0].id, targetBranch: target.value[0].id, title: title.value.trim(), body: body.value,
      reviewers: reviewers.value.map((r) => r.id), draft: draft.value, removeBranch: removeBranch.value,
    };
    const made = await forgeCreatePull(accountId, pull, newId());
    void useForge().ask(accountId, false);
    if (made.reviewersMissing) ui.toast("info", t("forge.newPull.reviewersMissing"));
    if (closed) return;
    openPull(accountId, made.reference, pull.title);
    emit("close");
  });
};
</script>
<template>
  <UiDialog :title="t('forge.newPull.title')" :description="account.name" :width="600" @close="emit('close')">
    <form id="forge-pull-new" class="flex flex-col gap-3" novalidate @submit.prevent="save">
      <UiField v-if="!props.project" v-slot="{ id, invalid }" :label="t('forge.newPull.project')" :error="required(!!path)"><PickList :id="id" v-model="project" :label="t('forge.newPull.project')" :load="searchProjects(accountId)" :invalid="invalid" /></UiField>
      <UiError v-if="detailError" :error="detailError" inline @retry="load()" />
      <div class="grid grid-cols-2 gap-x-4">
        <UiField v-slot="{ id, invalid }" :label="t('forge.newPull.source')" :error="required(!!source.length)"><PickList :id="id" :key="path" v-model="source" :label="t('forge.newPull.source')" :load="searchBranches(accountId, path, likelyFirst)" :disabled="!path" :invalid="invalid" /></UiField>
        <UiField v-slot="{ id, invalid }" :label="t('forge.newPull.target')" :error="same ? t('forge.newPull.same') : required(!!target.length)"><PickList :id="id" :key="path" v-model="target" :label="t('forge.newPull.target')" :load="searchBranches(accountId, path)" :disabled="!path" :invalid="invalid" /></UiField>
      </div>
      <UiField v-slot="{ id, invalid }" :label="t('forge.newPull.name')" :error="required(!!title.trim())"><input :id="id" v-model="title" autofocus type="text" class="field" autocomplete="off" :aria-invalid="invalid" /></UiField>
      <UiField v-slot="{ id, describedby }" :label="t('forge.newPull.body')" optional :hint="t('forge.newPull.markdown')"><textarea :id="id" v-model="body" class="field resize-y" rows="7" :aria-describedby="describedby" /></UiField>
      <UiField v-slot="{ id }" :label="t('forge.newPull.reviewers')" optional><PickList :id="id" :key="path" v-model="reviewers" many :label="t('forge.newPull.reviewers')" :placeholder="t('forge.issue.nobody')" :load="searchPeople(accountId, path)" :disabled="!path" /></UiField>
      <div class="flex flex-col items-start gap-2">
        <UiCheck v-model="draft" :label="t('forge.newPull.draft')" />
        <UiCheck v-if="able?.removeBranchOnCreate" v-model="removeBranch" :label="t('forge.newPull.removeBranch')" />
      </div>
      <ActionError v-if="error" :error="error" creating />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="forge-pull-new" class="btn btn-primary" :disabled="busy"><UiSpinner v-if="busy" />{{ t("forge.newPull.create") }}</button>
    </template>
  </UiDialog>
</template>
