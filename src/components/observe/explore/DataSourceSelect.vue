<script setup lang="ts">
import { computed, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { CatalogItem } from "@/ipc/bindings/CatalogItem";
import type { Signal } from "@/ipc/bindings/Signal";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import { observeCatalog } from "@/ipc/commands";
import { useOperation } from "@/lib/observe/explore-query";

/** Data sources configured in Grafana: every query goes to one of them. */
const props = defineProps<{ source: SourceRef; signal: Signal }>();
const model = defineModel<string>({ required: true });
const emit = defineEmits<{ ready: [] }>();
const { t } = useI18n();
const { data, error, busy, run } = useOperation<CatalogItem[]>();
const load = () => run((opId) => observeCatalog(props.source, { kind: "dataSources", text: "", dataSource: "" }, opId));
/** Those that say they answer something else are left out. */
const usable = computed(() => (data.value ?? []).filter((d) => !d.signal || d.signal === props.signal));
const options = computed(() => usable.value.map((d) => ({ value: d.id, label: d.detail ? `${d.name} (${d.detail})` : d.name })));
watch(() => JSON.stringify(props.source), () => void load(), { immediate: true });
watch(usable, (list) => {
  if (!data.value || list.some((d) => d.id === model.value)) return;
  model.value = (list.find((d) => d.signal === props.signal) ?? (list.length === 1 ? list[0] : undefined))?.id ?? "";
  if (model.value) emit("ready");
});
</script>
<template>
  <button v-if="error" type="button" class="btn text-danger!" :title="error.message" @click="load">{{ t("observe.explore.dataSourcesFailed") }}</button>
  <UiSelect v-else v-model="model" class="w-44!" :options="options" :disabled="!options.length" :label="t('observe.explore.dataSource')" :placeholder="t(busy ? 'common.loading' : data && !options.length ? 'observe.explore.noDataSource' : 'observe.explore.dataSource')">
    <template v-if="busy" #icon><UiSpinner :size="12" /></template>
  </UiSelect>
</template>
