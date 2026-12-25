<script setup lang="ts">
import { Plus, Trash2 } from "@lucide/vue";
import { computed, reactive, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import { periodOptions, refreshOptions } from "@/lib/observe/period-options";
import { VARIABLE_NAME } from "@/lib/observe/variables";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import type { DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["dashboardEdit"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const entities = useEntities();
const { busy, error, submit } = useSubmit();
const touched = ref(false);
let next = 0;
const form = reactive({
  name: props.value.name,
  minutes: String(props.value.rangeMinutes || 60),
  secs: String(props.value.refreshSecs),
  variables: props.value.variables.map((v) => ({ key: next++, name: v.name, value: v.value, choices: v.choices.join(", ") })),
});
const periods = periodOptions(ref(Number(form.minutes)));
const intervals = refreshOptions(ref(Number(form.secs)));
const badName = (name: string, at: number) => {
  if (!VARIABLE_NAME.test(name.trim())) return t("observe.dashboard.variableName");
  return form.variables.findIndex((v) => v.name.trim() === name.trim()) < at ? t("observe.dashboard.variableRepeated") : null;
};
const valid = computed(() => !!form.name.trim() && form.variables.every((v, i) => !badName(v.name, i)));
const save = () => {
  touched.value = true;
  if (!valid.value) return;
  void submit(async () => {
    const variables = form.variables.map((v) => ({ name: v.name.trim(), value: v.value.trim(), choices: [...new Set(v.choices.split(",").map((c) => c.trim()).filter(Boolean))] }));
    await entities.save("dashboard", { ...(entities.dashboardById.get(props.value.id) ?? props.value), name: form.name.trim(), rangeMinutes: Number(form.minutes), refreshSecs: Number(form.secs), variables });
    emit("close");
  });
};
</script>
<template>
  <UiDialog :title="t('observe.dashboard.settings')" :width="600" @close="emit('close')">
    <form id="dashboard-edit" class="flex flex-col gap-4" novalidate @submit.prevent="save">
      <UiField v-slot="{ id, invalid }" :label="t('common.name')" :error="touched && !form.name.trim() ? t('form.required') : null"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" :aria-invalid="invalid" /></UiField>
      <div class="grid grid-cols-2 gap-4">
        <UiField v-slot="{ id }" :label="t('observe.dashboard.period')"><UiSelect :id="id" v-model="form.minutes" :options="periods" /></UiField>
        <UiField v-slot="{ id }" :label="t('observe.dashboard.refreshEvery')"><UiSelect :id="id" v-model="form.secs" :options="intervals" /></UiField>
      </div>
      <section class="border-t border-line pt-4" :aria-label="t('observe.dashboard.variables')">
        <h3 class="font-semibold">{{ t("observe.dashboard.variables") }}</h3>
        <p class="mb-3 mt-0.5 text-xs text-muted">{{ t("observe.dashboard.variablesBody") }}</p>
        <div v-for="(v, i) in form.variables" :key="v.key" class="mb-2 grid grid-cols-[1fr_1fr_1.4fr_28px] items-start gap-2">
          <UiField v-slot="{ id, invalid }" :label="t('common.name')" :error="touched ? badName(v.name, i) : null"><input :id="id" v-model="v.name" type="text" class="field font-mono" autocomplete="off" spellcheck="false" :aria-invalid="invalid" /></UiField>
          <UiField v-slot="{ id }" :label="t('observe.dashboard.variableValue')"><input :id="id" v-model="v.value" type="text" class="field" autocomplete="off" spellcheck="false" /></UiField>
          <UiField v-slot="{ id }" :label="t('observe.dashboard.variableChoices')" optional><input :id="id" v-model="v.choices" type="text" class="field" autocomplete="off" spellcheck="false" placeholder="production, staging" /></UiField>
          <IconButton class="mt-[21px]" :icon="Trash2" :size="14" :label="t('common.removeItem', { name: v.name })" @click="form.variables.splice(i, 1)" />
        </div>
        <button type="button" class="btn" @click="form.variables.push({ key: next++, name: '', value: '', choices: '' })"><Plus :size="14" aria-hidden="true" />{{ t("observe.dashboard.addVariable") }}</button>
      </section>
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="dashboard-edit" class="btn btn-primary" :disabled="busy">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
