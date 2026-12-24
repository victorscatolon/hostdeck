<script setup lang="ts">
import { reactive, ref } from "vue";
import AuthEditor, { authDraft, saveAuth } from "@/components/AuthEditor.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import type { Identity } from "@/ipc/bindings/Identity";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
const props = defineProps<{ value: Identity }>();
const emit = defineEmits<{ close: [] }>();
const entities = useEntities();
const { busy, error, submit } = useSubmit();
const form = reactive<Identity>({ ...props.value });
const auth = ref(authDraft(props.value.auth));
const valid = () => form.name.trim() !== "" && form.username.trim() !== "";
const save = () =>
  valid() &&
  submit(async () => {
    await saveAuth(auth.value, (a) => entities.save("identity", { ...form, name: form.name.trim(), username: form.username.trim(), auth: a }));
    emit("close");
  });
</script>
<template>
  <UiDialog :title="$t(value.id ? 'identity.edit' : 'identity.new')" :description="$t('identity.hint')" :width="560" @close="$emit('close')">
    <form id="identity-form" class="flex flex-col gap-3" @submit.prevent="save">
      <div class="grid grid-cols-2 gap-4">
        <UiField v-slot="{ id }" :label="$t('common.name')"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" /></UiField>
        <UiField v-slot="{ id }" :label="$t('host.username')"><input :id="id" v-model="form.username" type="text" class="field font-mono" autocomplete="off" spellcheck="false" /></UiField>
      </div>
      <AuthEditor v-model="auth" />
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="$emit('close')">{{ $t("common.cancel") }}</button>
      <button type="submit" form="identity-form" class="btn btn-primary" :disabled="busy || !valid()">{{ $t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
