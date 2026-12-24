<script setup lang="ts">
import { computed, reactive } from "vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiTags from "@/components/ui/UiTags.vue";
import type { Snippet } from "@/ipc/bindings/Snippet";
import { snippetVars } from "@/lib/snippet";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
const props = defineProps<{ value: Snippet }>();
const emit = defineEmits<{ close: [] }>();
const entities = useEntities();
const { busy, error, submit } = useSubmit();
const form = reactive<Snippet>({ ...props.value, tags: [...props.value.tags] });
const vars = computed(() => snippetVars(form.body));
const valid = computed(() => form.name.trim() !== "" && form.body.trim() !== "");
const save = () =>
  valid.value &&
  submit(async () => {
    await entities.save("snippet", { ...form, name: form.name.trim() });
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
      <p v-if="vars.length" class="text-xs text-muted">{{ $t("snippet.variables") }}: <span class="font-mono">{{ vars.map((v) => v.name).join(", ") }}</span></p>
      <UiField v-slot="{ id }" :label="$t('common.tags')" optional><UiTags :id="id" v-model="form.tags" :suggestions="entities.allTags" /></UiField>
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="$emit('close')">{{ $t("common.cancel") }}</button>
      <button type="submit" form="snippet-form" class="btn btn-primary" :disabled="busy || !valid">{{ $t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
