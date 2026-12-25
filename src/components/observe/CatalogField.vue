<script setup lang="ts">
import { List, Pencil } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { CatalogItem } from "@/ipc/bindings/CatalogItem";

/** Typed by hand, or picked from what the tool lists. */
const model = defineModel<string>({ required: true });
const props = defineProps<{ label: string; optional?: boolean; hint?: string; error?: string | null; load: () => Promise<CatalogItem[] | null> }>();
const { t } = useI18n();
const items = ref<CatalogItem[] | null>(null);
const busy = ref(false);
const none = ref(false);
async function list() {
  busy.value = true;
  try {
    const found = await props.load();
    if (!found) return;
    none.value = !found.length;
    items.value = found.length ? found : null;
  } finally {
    busy.value = false;
  }
}
const options = computed(() => {
  const all = (items.value ?? []).map((i) => ({ value: i.id, label: [i.name || i.id, i.name && i.name !== i.id && i.id, i.detail].filter(Boolean).join(" · ") }));
  return model.value && !all.some((o) => o.value === model.value) ? [{ value: model.value, label: model.value }, ...all] : all;
});
</script>
<template>
  <UiField v-slot="{ id, invalid, describedby }" :label="label" :optional="optional" :hint="none ? t('observe.source.listEmpty') : hint" :error="error">
    <div class="flex gap-1.5">
      <UiSelect v-if="items" :id="id" v-model="model" :options="options" :placeholder="t('observe.source.choose')" />
      <input v-else :id="id" v-model="model" type="text" class="field font-mono" autocomplete="off" spellcheck="false" :aria-invalid="invalid" :aria-describedby="describedby" />
      <IconButton v-if="items" class="size-7!" :icon="Pencil" :size="14" :label="t('observe.source.typeIt', { name: label })" @click="items = null" />
      <button v-else type="button" class="btn" :disabled="busy" :aria-label="t('observe.source.listOf', { name: label })" @click="list"><UiSpinner v-if="busy" :size="13" /><List v-else :size="13" aria-hidden="true" />{{ t("observe.source.listIt") }}</button>
    </div>
  </UiField>
</template>
