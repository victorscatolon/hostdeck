<script setup lang="ts">
import { save, shownPath } from "@/lib/dialog";
import { ref } from "vue";
import { useI18n } from "vue-i18n";
import JobStatus from "@/components/JobStatus.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import type { ExportFormat } from "@/ipc/bindings/ExportFormat";
import { dbExport } from "@/ipc/commands";
import { ENGINES } from "@/lib/engines";
import { useJob } from "@/lib/use-job";
import { useUi } from "@/stores/ui";
const props = defineProps<{ sessionId: string; driver: DbDriver; sql: string; name: string }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const { busy, error, progress, done, run, cancel } = useJob();
const format = ref<ExportFormat>("csv");
const formats = (["csv", "json", "sql"] as const).filter((v) => v !== "sql" || ENGINES[props.driver].sql).map((v) => ({ value: v, label: t(`export.format.${v}`) }));
async function go() {
  const path = await save({ defaultPath: `${props.name.replace(/[^\p{L}\p{N}_.-]+/gu, "_")}.${format.value}`, filters: [{ name: format.value.toUpperCase(), extensions: [format.value] }] });
  if (!path) return;
  await run((op, onProgress) => dbExport(props.sessionId, props.sql, format.value, path, op, onProgress));
  if (!done.value) return;
  useUi().ok(t("export.done"), shownPath(path));
  emit("close");
}
</script>
<template>
  <UiDialog :title="t('export.title')" :description="t('export.body')" :width="460" :strict="busy" @close="emit('close')">
    <pre class="mb-3 max-h-28 overflow-auto whitespace-pre-wrap rounded-md border border-line bg-raised px-2.5 py-1.5 font-mono text-xs [overflow-wrap:anywhere]">{{ sql }}</pre>
    <UiField v-slot="{ id }" :label="t('export.formatLabel')"><UiSelect :id="id" :model-value="format" :options="formats" :disabled="busy" @update:model-value="format = $event as ExportFormat" /></UiField>
    <JobStatus v-if="busy" class="mt-4" :progress="progress" :label="t('export.running')" />
    <UiError v-if="error" class="mt-3" :error="error" inline />
    <template #footer>
      <button type="button" class="btn" @click="busy ? cancel() : emit('close')">{{ t("common.cancel") }}</button>
      <button type="button" class="btn btn-primary" :disabled="busy" @click="go">{{ t("export.choose") }}</button>
    </template>
  </UiDialog>
</template>
