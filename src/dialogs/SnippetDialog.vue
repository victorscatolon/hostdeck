<script setup lang="ts">
import { computed, reactive } from "vue";
import { useI18n } from "vue-i18n";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiTags from "@/components/ui/UiTags.vue";
import type { CredentialRef } from "@/ipc/bindings/CredentialRef";
import type { Snippet } from "@/ipc/bindings/Snippet";
import { credentialValues, snippetCredentials, snippetVars } from "@/lib/snippet";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
const props = defineProps<{ value: Snippet }>();
const emit = defineEmits<{ close: [] }>();
const entities = useEntities();
const { busy, error, submit } = useSubmit();
const { t } = useI18n();
const form = reactive<Snippet>({ ...props.value, tags: [...props.value.tags], credentials: { ...props.value.credentials } });
const vars = computed(() => snippetVars(form.body));
const values = computed(() => credentialValues(entities.lists.credential));
const options = computed(() => [{ value: "", label: t("snippet.askValue") }, ...values.value.map((v) => ({ value: v.secretId, label: v.label }))]);
const bound = computed(() => snippetCredentials(form, entities.credentialById));
function chosen(name: string) {
  const ref = bound.value[name] as CredentialRef | undefined;
  return (ref && values.value.find((v) => v.ref.credentialId === ref.credentialId && v.ref.fieldId === ref.fieldId)?.secretId) ?? "";
}
function choose(name: string, secretId: string) {
  const value = values.value.find((v) => v.secretId === secretId);
  if (value) form.credentials[name] = value.ref;
  else delete form.credentials[name];
}
const valid = computed(() => form.name.trim() !== "" && form.body.trim() !== "");
const save = () =>
  valid.value &&
  submit(async () => {
    await entities.save("snippet", { ...form, name: form.name.trim(), credentials: bound.value });
    emit("close");
  });
</script>
<template>
  <UiDialog :title="$t(value.id ? 'snippet.edit' : 'snippet.new')" :width="600" @close="$emit('close')">
    <form id="snippet-form" class="flex flex-col gap-3" @submit.prevent="save">
      <UiField v-slot="{ id }" :label="$t('common.name')"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" /></UiField>
      <UiField v-slot="{ id }" :label="$t('snippet.description')" optional><input :id="id" v-model="form.description" type="text" class="field" /></UiField>
      <UiField v-slot="{ id, describedby }" :label="$t('snippet.body')" :hint="$t('snippet.varsHint', { a: '{' + '{name}' + '}', b: '{' + '{name:value}' + '}' })">
        <textarea :id="id" v-model="form.body" rows="8" class="field font-mono text-xs" spellcheck="false" :aria-describedby="describedby" />
      </UiField>
      <fieldset v-if="vars.length" class="flex flex-col gap-1.5">
        <legend class="mb-1 text-xs font-medium text-muted">{{ $t("snippet.variables") }}</legend>
        <div v-for="v in vars" :key="v.name" class="grid grid-cols-[minmax(0,1fr)_minmax(0,2fr)] items-center gap-3">
          <span class="truncate font-mono text-xs" :title="v.name">{{ v.name }}</span>
          <UiSelect :model-value="chosen(v.name)" :options="options" :label="$t('snippet.valueOf', { name: v.name })" @update:model-value="choose(v.name, $event)" />
        </div>
        <p v-if="Object.keys(bound).length" class="text-xs text-muted">{{ $t("snippet.keysHint") }}</p>
      </fieldset>
      <UiField v-slot="{ id }" :label="$t('common.tags')" optional><UiTags :id="id" v-model="form.tags" :suggestions="entities.allTags" /></UiField>
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="$emit('close')">{{ $t("common.cancel") }}</button>
      <button type="submit" form="snippet-form" class="btn btn-primary" :disabled="busy || !valid">{{ $t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
