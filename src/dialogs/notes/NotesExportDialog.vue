<script setup lang="ts">
import { saveFolder, shownPath } from "@/lib/dialog";
import { TriangleAlert } from "@lucide/vue";
import { computed, ref, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import JobStatus from "@/components/JobStatus.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import type { ObsidianReport } from "@/ipc/bindings/ObsidianReport";
import { notesExport } from "@/ipc/commands";
import { flushNoteDocs } from "@/lib/notes/doc";
import { useJob } from "@/lib/use-job";
import { useNotes } from "@/stores/notes";
import type { DialogMap } from "@/stores/ui";
import TransferIssues from "./TransferIssues.vue";
import { countList, folderName, joinPath } from "./counts";
const props = defineProps<DialogMap["notesExport"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const { busy, error, progress, run, cancel } = useJob();
const title = useNotes().notebooks.find((n) => n.id === props.notebookId)?.name ?? "";
const parent = ref("");
const folder = ref(folderName(title));
const unsaved = ref(false);
const report = shallowRef<ObsidianReport | null>(null);
const valid = computed(() => folder.value.trim() !== "" && folderName(folder.value.trim()) === folder.value.trim());
const path = computed(() => joinPath(parent.value, folder.value.trim()));

async function pick() {
  const chosen = await saveFolder();
  if (chosen) parent.value = chosen;
}
const go = () =>
  run(async (op, onProgress) => {
    unsaved.value = !(await flushNoteDocs());
    if (!unsaved.value) report.value = await notesExport(props.notebookId, path.value, op, onProgress);
  });
</script>
<template>
  <UiDialog :title="t('notes.transfer.export.title', { name: title })" :description="t('notes.transfer.export.body')" :width="560" :strict="busy" @close="emit('close')">
    <div v-if="report" class="flex flex-col gap-3">
      <div role="status">
        <p class="font-semibold">{{ t("notes.transfer.export.done", { list: countList(t, report) }) }}</p>
        <p v-if="shownPath(path)" class="selectable mt-1 text-muted [overflow-wrap:anywhere]">{{ t("notes.transfer.export.doneIn", { path }) }}</p>
      </div>
      <TransferIssues :issues="report.issues" :more="report.moreIssues" />
    </div>
    <form v-else id="notes-export-form" class="flex flex-col gap-3" @submit.prevent="parent && valid && go()">
      <div class="flex items-start gap-2.5 rounded-md bg-danger-soft px-3 py-2.5">
        <TriangleAlert :size="16" class="mt-px shrink-0 text-danger" aria-hidden="true" />
        <div>
          <p class="font-semibold">{{ t("notes.transfer.export.warning") }}</p>
          <p class="mt-0.5 text-muted">{{ t("notes.transfer.export.warningBody") }}</p>
        </div>
      </div>
      <UiField v-slot="{ id }" :label="t('notes.transfer.export.parent')">
        <div class="flex gap-2">
          <input :id="id" :value="shownPath(parent) ?? (parent && t('device.folderChosen'))" type="text" readonly class="field font-mono text-xs" />
          <button type="button" class="btn" :disabled="busy" @click="pick">{{ t("common.browse") }}</button>
        </div>
      </UiField>
      <UiField v-slot="{ id, invalid, describedby }" :label="t('notes.transfer.export.folder')" :hint="t('notes.transfer.export.folderHint')" :error="valid ? null : t('notes.transfer.export.folderInvalid')">
        <input :id="id" v-model="folder" type="text" class="field" autocomplete="off" spellcheck="false" :aria-invalid="invalid" :aria-describedby="describedby" :disabled="busy" />
      </UiField>
      <JobStatus v-if="busy" :progress="progress" :label="t('notes.transfer.export.running')" />
      <p v-if="unsaved && !busy" role="alert" class="rounded-md bg-danger-soft px-3 py-2">{{ t("notes.transfer.export.unsaved") }}</p>
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <button v-if="report" type="button" class="btn btn-primary" @click="emit('close')">{{ t("common.close") }}</button>
      <template v-else>
        <button type="button" class="btn" @click="busy ? cancel() : emit('close')">{{ t("common.cancel") }}</button>
        <button type="submit" form="notes-export-form" class="btn btn-primary" :disabled="busy || !parent || !valid">{{ t("notes.transfer.export.run") }}</button>
      </template>
    </template>
  </UiDialog>
</template>
