<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import EnvBadge from "@/components/EnvBadge.vue";
import JobStatus from "@/components/JobStatus.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { CsvPreview } from "@/ipc/bindings/CsvPreview";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import type { TableRef } from "@/ipc/bindings/TableRef";
import { dbCsvImport, dbCsvPreview } from "@/ipc/commands";
import { formatNumber } from "@/lib/format";
import { tableLabel } from "@/lib/sql";
import { useSubmit } from "@/lib/use-form";
import { useJob } from "@/lib/use-job";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";
const props = defineProps<{ sessionId: string; connection: DbConnection; table: TableRef; columns: string[] }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const reading = useSubmit();
const { busy, error, progress, done, run, cancel } = useJob();
const env = computed(() => useEntities().dbEnv(props.connection.id));
const path = ref("");
const preview = ref<CsvPreview | null>(null);
const delimiter = ref("");
const hasHeader = ref(true);
const nullText = ref("");
const useNull = ref(true);
/** Coluna da tabela por coluna do CSV; "" ignora. */
const mapping = ref<string[]>([]);
const delimiters = computed(() => [{ value: "", label: t("csv.auto") }, { value: ",", label: t("csv.comma") }, { value: ";", label: t("csv.semicolon") }, { value: "\t", label: t("csv.tab") }, { value: "|", label: t("csv.pipe") }]);
const targets = computed(() => [{ value: "", label: t("csv.ignore") }, ...props.columns.map((c) => ({ value: c, label: c }))]);
const headers = computed(() => preview.value?.rows[0] ?? []);
const sample = computed(() => preview.value?.rows.slice(hasHeader.value ? 1 : 0, 6) ?? []);
const used = computed(() => mapping.value.filter(Boolean));
const repeated = computed(() => used.value.find((c, i) => used.value.indexOf(c) !== i));
function guess() {
  const byName = new Map(props.columns.map((c) => [c.toLowerCase(), c]));
  mapping.value = headers.value.map((h, i) => (hasHeader.value ? (byName.get(h.trim().toLowerCase()) ?? "") : (props.columns[i] ?? "")));
}
const read = () => reading.submit(async () => {
  preview.value = await dbCsvPreview(path.value, delimiter.value || null);
  guess();
});
async function pick() {
  const file = await open({ multiple: false, filters: [{ name: "CSV", extensions: ["csv", "tsv", "txt"] }] });
  if (!file) return;
  path.value = file;
  await read();
}
async function go() {
  let rows = 0;
  await run(async (op, onProgress) => {
    rows = await dbCsvImport(props.sessionId, { path: path.value, table: props.table, delimiter: preview.value!.delimiter, hasHeader: hasHeader.value, mapping: mapping.value.map((m) => m || null), nullText: useNull.value ? nullText.value : null }, op, onProgress);
  });
  if (!done.value) return;
  useUi().ok(t("csv.done", { n: formatNumber(rows) }, rows));
  emit("close");
}
</script>
<template>
  <UiDialog :title="t('csv.title')" :description="t('csv.body')" :width="720" :tone="env === 'production' ? 'prod' : undefined" :strict="busy" @close="emit('close')">
    <p class="mb-3 flex items-center gap-2"><EnvBadge :env="env" /><span class="font-semibold">{{ connection.name }}</span><span class="font-mono text-xs text-muted">{{ tableLabel(table) }}</span></p>
    <div class="mb-3 flex gap-2"><input :value="path" type="text" readonly class="field font-mono text-xs" :aria-label="t('csv.file')" :placeholder="t('csv.pick')" /><button type="button" class="btn" :disabled="busy" @click="pick">{{ t("common.browse") }}</button></div>
    <UiError v-if="reading.error.value" class="mb-3" :error="reading.error.value" inline />
    <template v-if="preview">
      <div class="mb-3 grid grid-cols-[180px_1fr] items-end gap-4">
        <UiField v-slot="{ id }" :label="t('csv.delimiter')"><UiSelect :id="id" v-model="delimiter" :options="delimiters" :disabled="busy" @update:model-value="read" /></UiField>
        <div class="flex h-7 items-center gap-5">
          <UiCheck v-model="hasHeader" :label="t('csv.header')" @update:model-value="guess" />
          <UiCheck v-model="useNull" :label="t('csv.nullAs')" /><input v-if="useNull" v-model="nullText" type="text" class="field max-w-24 font-mono text-xs" :placeholder="t('csv.emptyText')" :aria-label="t('csv.nullAs')" />
        </div>
      </div>
      <div class="overflow-x-auto rounded-md border border-line">
        <table class="text-xs">
          <thead><tr class="bg-panel"><th v-for="(h, i) in headers" :key="i" scope="col" class="min-w-36 border-r border-line p-1.5 text-left font-normal last:border-0">
            <span class="mb-1 block truncate font-mono font-semibold">{{ hasHeader ? h : t("csv.column", { n: i + 1 }) }}</span>
            <UiSelect :model-value="mapping[i] ?? ''" :options="targets" :label="t('csv.mapTo', { name: h })" @update:model-value="mapping[i] = $event" />
          </th></tr></thead>
          <tbody><tr v-for="(r, i) in sample" :key="i" class="border-t border-line"><td v-for="(c, j) in r" :key="j" class="max-w-52 truncate border-r border-line px-2 py-1 font-mono last:border-0" :class="!mapping[j] && 'text-faint line-through'">{{ c }}</td></tr></tbody>
        </table>
      </div>
      <p v-if="repeated" class="mt-2 text-danger" role="alert">{{ t("csv.repeated", { name: repeated }) }}</p>
    </template>
    <JobStatus v-if="busy" class="mt-4" :progress="progress" :label="t('csv.running')" />
    <UiError v-if="error" class="mt-3" :error="error" inline />
    <template #footer>
      <button type="button" class="btn" @click="busy ? cancel() : emit('close')">{{ t("common.cancel") }}</button>
      <button type="button" class="btn btn-primary" :disabled="busy || !preview || !used.length || !!repeated" @click="go">{{ t("csv.run") }}</button>
    </template>
  </UiDialog>
</template>
