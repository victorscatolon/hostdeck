<script setup lang="ts">
import { KeySquare, X } from "@lucide/vue";
import { computed, nextTick, ref } from "vue";
import { useI18n } from "vue-i18n";
import SecretInput from "@/components/SecretInput.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { ApiValue } from "@/ipc/bindings/ApiValue";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import type { SecretDraft } from "@/lib/secrets";
import { credentialValues } from "@/lib/snippet";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";
import VarInput from "./VarInput.vue";

/** A typed value goes to the core once, in `value`, and comes back as `secretId`. */
const model = defineModel<ApiValue>({ required: true });
const props = defineProps<{ id?: string; label?: string; variables?: ApiVisibleVariable[]; multiline?: boolean; placeholder?: string }>();
const { t } = useI18n();
const entities = useEntities();
const ui = useUi();
const field = ref<InstanceType<typeof VarInput> | null>(null);

const values = computed(() => credentialValues(entities.lists.credential));
const linked = computed(() => {
  const ref_ = model.value.credential;
  return ref_ && (values.value.find((v) => v.ref.credentialId === ref_.credentialId && v.ref.fieldId === ref_.fieldId)?.label ?? t("api.pane.secret.keyMissing"));
});
const plain = (value: string): ApiValue => ({ value, secretId: null, credential: null });
async function onStored(draft: SecretDraft) {
  if (!draft.removed && !draft.value) return;
  model.value = plain(draft.value);
  // The first letter of the new value was typed in the other field.
  await nextTick();
  field.value?.focus();
}
function pick() {
  const items = values.value.map((v, i) => ({ id: String(i), label: v.label }));
  if (!items.length) return ui.info(t("api.pane.secret.noKeys"), t("api.pane.secret.noKeysBody"));
  ui.open("notesPick", {
    title: t("api.pane.secret.pick"),
    items,
    resolve: (id) => {
      const chosen = id === null ? undefined : values.value[Number(id)];
      if (chosen) model.value = { value: "", secretId: null, credential: chosen.ref };
    },
  });
}
</script>
<template>
  <div class="flex items-start gap-1">
    <div v-if="linked" class="field flex min-w-0 flex-1 items-center gap-1.5 pr-0.5">
      <KeySquare :size="13" class="shrink-0 text-muted" aria-hidden="true" />
      <span :id="id" class="min-w-0 flex-1 truncate" :class="linked === t('api.pane.secret.keyMissing') && 'text-danger'">{{ linked }}</span>
      <IconButton :icon="X" :size="13" :label="t('api.pane.secret.unlink')" @click="model = plain('')" />
    </div>
    <div v-else-if="model.secretId" class="min-w-0 flex-1"><SecretInput :id="id" :model-value="{ id: model.secretId, value: '', removed: false }" :multiline="multiline" @update:model-value="onStored" /></div>
    <textarea v-else-if="props.multiline" :id="id" :value="model.value" rows="4" class="field flex-1 font-mono text-xs" spellcheck="false" autocomplete="off" :aria-label="label" :placeholder="placeholder" @input="model = plain(($event.target as HTMLTextAreaElement).value)" />
    <VarInput v-else :id="id" ref="field" class="flex-1" secret :model-value="model.value" :variables="variables" :label="label" :placeholder="placeholder ?? t('api.pane.secret.placeholder', { example: '{{token}}' })" @update:model-value="model = plain($event)" />
    <IconButton v-if="!linked" class="size-7!" :icon="KeySquare" :size="14" :label="t('api.pane.secret.pick')" @click="pick" />
  </div>
</template>
