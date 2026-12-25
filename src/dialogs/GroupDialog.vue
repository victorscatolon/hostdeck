<script setup lang="ts">
import { computed, reactive } from "vue";
import { useI18n } from "vue-i18n";
import UiColor from "@/components/ui/UiColor.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { Group } from "@/ipc/bindings/Group";
import type { GroupScope } from "@/ipc/bindings/GroupScope";
import { groupOptions } from "@/lib/options";
import { descendants } from "@/lib/tree";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
const props = defineProps<{ value: Group }>();
const emit = defineEmits<{ close: [] }>();
const entities = useEntities();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const form = reactive<Group>({ ...props.value });
// Prevents cycles: the group itself and those inside it cannot be the parent.
const parents = groupOptions(() => form.scope, () => (form.id ? descendants(entities.lists.group, form.id) : new Set()));
const scopes = computed(() => [{ value: "host", label: t("sidebar.hosts") }, { value: "database", label: t("sidebar.databases") }, { value: "api", label: t("sidebar.apis") }, { value: "remote", label: t("remote.title") }]);
function setScope(scope: GroupScope) {
  form.scope = scope;
  form.parentId = null;
}
/** The groups of the credentials are the projects. */
const texts = computed(() => (form.scope === "credential" ? "project" : "group"));
const save = () =>
  form.name.trim() &&
  submit(async () => {
    await entities.save("group", { ...form, name: form.name.trim() });
    emit("close");
  });
</script>
<template>
  <UiDialog :title="$t(value.id ? `${texts}.edit` : `${texts}.new`)" :width="420" @close="$emit('close')">
    <form id="group-form" class="flex flex-col gap-3" @submit.prevent="save">
      <UiField v-slot="{ id }" :label="$t('common.name')"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" /></UiField>
      <UiField v-if="!value.id && !value.parentId && texts === 'group'" v-slot="{ id }" :label="$t('group.scope')"><UiSelect :id="id" :model-value="form.scope" :options="scopes" @update:model-value="setScope($event as GroupScope)" /></UiField>
      <UiField v-slot="{ id }" :label="$t('group.parent')"><UiSelect :id="id" :model-value="form.parentId ?? ''" :options="parents" @update:model-value="form.parentId = $event || null" /></UiField>
      <UiField :label="$t('common.color')"><UiColor v-model="form.color" :label="$t('common.color')" /></UiField>
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="$emit('close')">{{ $t("common.cancel") }}</button>
      <button type="submit" form="group-form" class="btn btn-primary" :disabled="busy || !form.name.trim()">{{ $t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
