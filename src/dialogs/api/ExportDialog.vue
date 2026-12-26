<script setup lang="ts">
import { save, saveFolder, shownPath } from "@/lib/dialog";
import { baseName } from "@/lib/paths";
import { computed, reactive, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import ConversionNotes from "@/components/api/import/ConversionNotes.vue";
import EnvBadge from "@/components/EnvBadge.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import ApiError from "@/components/api/fields/ApiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ApiExportOptions } from "@/ipc/bindings/ApiExportOptions";
import type { ApiExportSummary } from "@/ipc/bindings/ApiExportSummary";
import type { ApiFormat } from "@/ipc/bindings/ApiFormat";
import { apiExport } from "@/ipc/commands";
import { EXPORT_FORMATS, fileName, FORMAT_NAMES } from "@/lib/api/collections/formats";
import { useSubmit } from "@/lib/use-form";
import { useApi } from "@/stores/api";
import type { DialogMap } from "@/stores/ui";
const props = defineProps<DialogMap["apiExport"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const api = useApi();
const { busy, error, submit } = useSubmit();
const collection = computed(() => api.collectionById.get(props.collectionId));
const options = reactive<ApiExportOptions>({ format: "postman21", environmentIds: [], secrets: false, examples: true });
const formats = computed(() => EXPORT_FORMATS.map(({ format }) => ({ value: format, label: FORMAT_NAMES[format] })));
const target = computed(() => EXPORT_FORMATS.find((f) => f.format === options.format)!);
/** Only these write the environments next to the collection. */
const withEnvironments = computed(() => options.format.startsWith("postman"));
const environments = computed(() => api.environmentsOf(props.collectionId));
const result = shallowRef<ApiExportSummary | null>(null);
function toggle(id: string, on: boolean) {
  options.environmentIds = on ? [...options.environmentIds, id] : options.environmentIds.filter((x) => x !== id);
}
async function run() {
  const { extension } = target.value;
  const name = fileName(collection.value?.name ?? "");
  const path = extension ? await save({ defaultPath: `${name}.${extension}` }) : await saveFolder(t("api.shell.export.folder"));
  if (!path) return;
  await submit(async () => {
    result.value = await apiExport(props.collectionId, path, { ...options, environmentIds: withEnvironments.value ? options.environmentIds : [] });
  });
}
</script>
<template>
  <UiDialog :title="t('api.shell.export.title', { name: collection?.name ?? '' })" :width="560" @close="emit('close')">
    <div v-if="result" role="status" class="flex flex-col gap-3">
      <p class="font-semibold">{{ t("api.shell.export.done") }}</p>
      <ul class="selectable rounded-md border border-line px-3 py-2 font-mono text-xs"><li v-for="f in result.files" :key="f" class="[overflow-wrap:anywhere]">{{ shownPath(f) ?? baseName(f) }}</li></ul>
      <ConversionNotes :notes="result.notes" :title="t('api.shell.export.review')" />
    </div>
    <div v-else class="flex flex-col gap-4">
      <UiField v-slot="{ id }" :label="t('api.shell.export.format')" :hint="t(`api.shell.export.about.${options.format}`)"><UiSelect :id="id" :model-value="options.format" :options="formats" @update:model-value="options.format = $event as ApiFormat" /></UiField>
      <fieldset v-if="withEnvironments && environments.length">
        <legend class="mb-1 text-xs font-medium text-muted">{{ t("api.shell.export.environments") }}</legend>
        <ul class="rounded-md border border-line">
          <li v-for="e in environments" :key="e.id" class="flex h-8 items-center gap-2 border-b border-line px-2.5 last:border-0">
            <UiCheck class="flex-1" :model-value="options.environmentIds.includes(e.id)" :label="e.name" @update:model-value="toggle(e.id, $event === true)" /><EnvBadge :env="e.environment" />
          </li>
        </ul>
      </fieldset>
      <div class="flex flex-col items-start gap-2">
        <UiCheck :model-value="options.examples" :label="t('api.shell.export.examples')" @update:model-value="options.examples = $event === true" />
        <UiCheck :model-value="options.secrets" :label="t('api.shell.export.secrets')" @update:model-value="options.secrets = $event === true" />
      </div>
      <p v-if="options.secrets" role="alert" class="rounded-md bg-danger-soft px-3 py-2.5">{{ t("api.shell.export.secretsBody") }}</p>
      <ApiError v-if="error" :error="error" />
    </div>
    <template #footer>
      <button v-if="result" type="button" class="btn btn-primary" @click="emit('close')">{{ t("common.close") }}</button>
      <template v-else>
        <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
        <button type="button" class="btn" :class="options.secrets ? 'btn-danger' : 'btn-primary'" :disabled="busy" @click="run"><UiSpinner v-if="busy" />{{ t(options.secrets ? "api.shell.export.withSecrets" : target.extension ? "api.shell.export.chooseFile" : "api.shell.export.chooseFolder") }}</button>
      </template>
    </template>
  </UiDialog>
</template>
