<script setup lang="ts">
import { computed, reactive, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSwitch from "@/components/ui/UiSwitch.vue";
import type { Forward } from "@/ipc/bindings/Forward";
import type { ForwardKind } from "@/ipc/bindings/ForwardKind";
import { hostOptions } from "@/lib/options";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
const props = defineProps<{ value: Forward }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const form = reactive<Forward>({ ...props.value });
const touched = ref(false);
const hosts = hostOptions();
const kinds = (["local", "remote", "dynamic"] as const).map((v) => ({ value: v, label: t(`tunnel.kind.${v}`) }));
const port = (n: number, min: number) => Number.isInteger(n) && n >= min && n <= 65535;
const invalid = computed(() => ({
  name: !form.name.trim(),
  host: !form.hostId,
  bindPort: !port(form.bindPort, 0),
  target: form.kind !== "dynamic" && !form.targetAddress.trim(),
  targetPort: form.kind !== "dynamic" && !port(form.targetPort, 1),
}));
/** Listening beyond the loopback exposes the destination to the whole network. */
const exposed = computed(() => !["127.0.0.1", "localhost", "::1", ""].includes(form.bindAddress.trim()));
const save = () => {
  touched.value = true;
  if (Object.values(invalid.value).some(Boolean)) return;
  void submit(async () => {
    await useEntities().save("forward", { ...form, name: form.name.trim(), bindAddress: form.bindAddress.trim() || "127.0.0.1" });
    emit("close");
  });
};
</script>
<template>
  <UiDialog :title="t(value.id ? 'tunnel.edit' : 'tunnel.new')" :description="t(`tunnel.explain.${form.kind}`)" :width="520" @close="$emit('close')">
    <form id="forward-form" class="grid grid-cols-[1fr_1fr_90px] gap-x-4 gap-y-3" novalidate @submit.prevent="save">
      <UiField v-slot="{ id }" :label="t('tunnel.kindLabel')"><UiSelect :id="id" :model-value="form.kind" :options="kinds" @update:model-value="form.kind = $event as ForwardKind" /></UiField>
      <UiField v-slot="{ id, invalid: bad }" class="col-span-2" :label="t('common.name')" :error="touched && invalid.name ? t('form.required') : null"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" :aria-invalid="bad" /></UiField>
      <UiField v-slot="{ id }" class="col-span-3" :label="t('tunnel.host')" :error="touched && invalid.host ? t('form.required') : null"><UiSelect :id="id" v-model="form.hostId" :options="hosts" :placeholder="t('tunnel.pickHost')" /></UiField>
      <UiField v-slot="{ id }" class="col-span-2" :label="t(form.kind === 'remote' ? 'tunnel.bindRemote' : 'tunnel.bindLocal')" :error="exposed ? t('tunnel.exposed') : null"><input :id="id" v-model="form.bindAddress" type="text" class="field font-mono" spellcheck="false" /></UiField>
      <UiField v-slot="{ id, invalid: bad }" :label="t('host.port')" :hint="t('tunnel.zeroPort')" :error="touched && invalid.bindPort ? t('form.portInvalid') : null"><input :id="id" v-model.number="form.bindPort" type="number" min="0" max="65535" class="field font-mono" :aria-invalid="bad" /></UiField>
      <template v-if="form.kind !== 'dynamic'">
        <UiField v-slot="{ id, invalid: bad }" class="col-span-2" :label="t(form.kind === 'remote' ? 'tunnel.targetLocal' : 'tunnel.targetRemote')" :error="touched && invalid.target ? t('form.required') : null"><input :id="id" v-model="form.targetAddress" type="text" class="field font-mono" spellcheck="false" :aria-invalid="bad" /></UiField>
        <UiField v-slot="{ id, invalid: bad }" :label="t('host.port')" :error="touched && invalid.targetPort ? t('form.portInvalid') : null"><input :id="id" v-model.number="form.targetPort" type="number" min="1" max="65535" class="field font-mono" :aria-invalid="bad" /></UiField>
      </template>
      <UiSwitch v-model="form.autoStart" class="col-span-3 mt-1" :label="t('tunnel.autoStart')" :hint="t('tunnel.autoStartHint')" />
      <UiError v-if="error" class="col-span-3" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="$emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="forward-form" class="btn btn-primary" :disabled="busy">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
