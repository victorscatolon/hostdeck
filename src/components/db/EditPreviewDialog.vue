<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import EnvBadge from "@/components/EnvBadge.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import type { RowEdit } from "@/ipc/bindings/RowEdit";
import type { TableRef } from "@/ipc/bindings/TableRef";
import { dbApplyEdits, dbPreviewEdits } from "@/ipc/commands";
import { copyText } from "@/lib/clipboard";
import { tableLabel } from "@/lib/sql";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
const props = defineProps<{ sessionId: string; connection: DbConnection; table: TableRef; edits: RowEdit[] }>();
const emit = defineEmits<{ close: []; applied: [rows: number] }>();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const sql = ref<string[] | null>(null);
const env = computed(() => useEntities().dbEnv(props.connection.id));
onMounted(() => submit(async () => void (sql.value = await dbPreviewEdits(props.sessionId, props.table, props.edits))));
const apply = () => submit(async () => {
  emit("applied", await dbApplyEdits(props.sessionId, props.table, props.edits));
  emit("close");
});
</script>
<template>
  <UiDialog :title="t('edits.title')" :description="t('edits.body')" :width="680" :tone="env === 'production' ? 'prod' : undefined" :strict="busy" @close="emit('close')">
    <p class="mb-2 flex items-center gap-2"><EnvBadge :env="env" /><span class="font-semibold">{{ connection.name }}</span><span class="font-mono text-xs text-muted">{{ tableLabel(table) }}</span></p>
    <p v-if="!sql && busy" class="flex items-center gap-2 py-4 text-muted"><UiSpinner />{{ t("edits.building") }}</p>
    <pre v-if="sql" class="max-h-[46vh] overflow-auto whitespace-pre-wrap rounded-md border border-line bg-raised px-3 py-2 font-mono text-xs leading-relaxed [overflow-wrap:anywhere]" data-test="edit-sql">{{ sql.join("\n") }}</pre>
    <UiError v-if="error" class="mt-3" :error="error" inline />
    <template #footer>
      <button type="button" class="btn" :disabled="!sql" @click="copyText(sql!.join('\n'))">{{ t("common.copy") }}</button><span class="flex-1" />
      <button type="button" class="btn" :disabled="busy" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="button" class="btn btn-primary" :disabled="busy || !sql" @click="apply">{{ t("edits.apply", { n: edits.length }, edits.length) }}</button>
    </template>
  </UiDialog>
</template>
