<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { computed, onMounted, onUnmounted, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import JobStatus from "@/components/JobStatus.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { ObsidianConflict } from "@/ipc/bindings/ObsidianConflict";
import type { ObsidianPreview } from "@/ipc/bindings/ObsidianPreview";
import type { ObsidianReport } from "@/ipc/bindings/ObsidianReport";
import type { ObsidianVault } from "@/ipc/bindings/ObsidianVault";
import { obsidianImport, obsidianPreview, obsidianVaults, opCancel } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { formatBytes } from "@/lib/format";
import { flushNoteDocs } from "@/lib/notes/doc";
import { useJob } from "@/lib/use-job";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";
import TransferIssues from "./TransferIssues.vue";
import { countList } from "./counts";
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const notes = useNotes();
const { busy, error, progress, done, run, cancel } = useJob();
const vaults = shallowRef<ObsidianVault[] | null>(null);
const path = ref("");
/** Empty creates a notebook. */
const target = ref("");
const name = ref("");
const attachments = ref(true);
const settings = ref(true);
const conflict = ref<ObsidianConflict>("skip");
const preview = shallowRef<ObsidianPreview | null>(null);
const previewError = shallowRef<AppError | null>(null);
const report = shallowRef<ObsidianReport | null>(null);
/** Notebook that an interrupted import left incomplete. */
const partial = ref("");

const vaultOptions = computed(() => {
  const list = vaults.value ?? [];
  const chosen = path.value && !list.some((v) => v.path === path.value) ? [{ value: path.value, label: path.value }] : [];
  return [...list.map((v) => ({ value: v.path, label: `${v.name} (${v.path})` })), ...chosen];
});
const targetOptions = computed(() => [{ value: "", label: t("notes.transfer.import.newNotebook") }, ...notes.notebooks.map((n) => ({ value: n.id, label: n.name }))]);
const conflictOptions = computed(() => (["skip", "replace", "keepBoth"] as const).map((value) => ({ value, label: t(`notes.transfer.import.conflicts.${value}`) })));
const total = computed(() => (preview.value ? preview.value.notes + preview.value.canvases + preview.value.bases + preview.value.files + preview.value.folders : 0));
const ready = computed(() => !busy.value && total.value > 0 && (target.value !== "" || name.value.trim() !== ""));

onMounted(async () => {
  try {
    vaults.value = await obsidianVaults();
  } catch (e) {
    vaults.value = [];
    previewError.value = toAppError(e);
  }
});

let previewOp = "";
function stopPreview() {
  if (previewOp) void opCancel(previewOp).catch(() => undefined);
  previewOp = "";
}
async function look() {
  stopPreview();
  preview.value = null;
  previewError.value = null;
  if (!path.value) return;
  const op = (previewOp = crypto.randomUUID());
  try {
    const found = await obsidianPreview(path.value, target.value || null, op);
    if (previewOp !== op) return;
    preview.value = found;
    if (!name.value.trim()) name.value = found.name;
  } catch (e) {
    if (previewOp === op) previewError.value = toAppError(e);
  } finally {
    if (previewOp === op) previewOp = "";
  }
}
watch(path, () => (name.value = ""));
watch([path, target], look);
onUnmounted(stopPreview);

async function browse() {
  const folder = await open({ directory: true, multiple: false });
  if (folder) path.value = folder;
}
async function go() {
  if (!ready.value) return;
  partial.value = "";
  const before = new Set(notes.notebooks.map((n) => n.id));
  const title = name.value.trim();
  await run(async (op, onProgress) => {
    // The comparison is with what is saved.
    await flushNoteDocs();
    report.value = await obsidianImport(
      { path: path.value, notebookId: target.value || null, name: title, conflict: conflict.value, attachments: attachments.value, settings: settings.value },
      op,
      onProgress,
    );
  });
  // Also after a failure: what was imported stays.
  await notes.load().catch(useUi().fail);
  if (done.value) return;
  const made = target.value ? undefined : notes.notebooks.find((n) => !before.has(n.id) && n.name === title);
  if (made) target.value = made.id;
  else if (target.value) void look();
  partial.value = notes.notebooks.find((n) => n.id === target.value)?.name ?? "";
}
function show() {
  if (!report.value) return;
  notes.select(report.value.notebookId);
  useUi().showSidebar("notes");
  emit("close");
}
</script>
<template>
  <UiDialog :title="t('notes.transfer.import.title')" :description="t('notes.transfer.import.body')" :width="640" :strict="busy" @close="emit('close')">
    <div v-if="report" class="flex flex-col gap-3">
      <p role="status" class="font-semibold">{{ t("notes.transfer.import.done", { list: countList(t, report) }) }}</p>
      <p v-if="report.skipped" class="text-muted">{{ t("notes.transfer.import.skipped", { n: report.skipped }, report.skipped) }}</p>
      <TransferIssues :issues="report.issues" :more="report.moreIssues" />
    </div>
    <form v-else id="obsidian-form" class="flex flex-col gap-3" @submit.prevent="go">
      <UiField v-slot="{ id, describedby }" :label="t('notes.transfer.import.source')" :hint="vaults?.length === 0 && !path ? t('notes.transfer.import.noVaults') : undefined">
        <div class="flex gap-2">
          <UiSelect :id="id" v-model="path" class="min-w-0 flex-1" :aria-describedby="describedby" :options="vaultOptions" :placeholder="t('notes.transfer.import.sourcePlaceholder')" :disabled="busy || (vaults !== null && !vaultOptions.length)" />
          <button type="button" class="btn" :disabled="busy" @click="browse">{{ t("common.browse") }}</button>
        </div>
      </UiField>
      <div class="grid grid-cols-2 gap-3">
        <UiField v-slot="{ id }" :label="t('notes.transfer.import.destination')">
          <UiSelect :id="id" v-model="target" :options="targetOptions" :disabled="busy" />
        </UiField>
        <UiField v-if="!target" v-slot="{ id }" :label="t('notes.transfer.import.name')">
          <input :id="id" v-model="name" type="text" class="field" autocomplete="off" :disabled="busy" />
        </UiField>
      </div>
      <p v-if="partial && !busy" role="status" class="rounded-md bg-hover px-3 py-2">{{ t("notes.transfer.import.partial", { name: partial }) }}</p>
      <JobStatus v-if="busy" :progress="progress" :label="t('notes.transfer.import.running')" />
      <UiError v-if="error" :error="error" inline />
      <template v-if="!busy">
        <UiError v-if="previewError" :error="previewError" inline @retry="look" />
        <p v-else-if="path && !preview" role="status" class="flex items-center gap-2 py-3 text-muted"><UiSpinner />{{ t("notes.transfer.import.reading") }}</p>
        <UiEmpty v-else-if="preview && !total" small :title="t('notes.transfer.import.empty')" />
        <template v-else-if="preview">
          <div role="status">
            <p>{{ t("notes.transfer.import.found", { list: countList(t, preview), size: formatBytes(preview.bytes) }) }}</p>
            <p v-if="!preview.isVault" class="mt-1 text-muted">{{ t("notes.transfer.import.notVault") }}</p>
            <p v-if="target" class="mt-1 text-muted">{{ t("notes.transfer.import.compared", { added: preview.added, changed: preview.changed, unchanged: preview.unchanged }) }}</p>
          </div>
          <UiField v-if="target && preview.changed" v-slot="{ id, describedby }" :label="t('notes.transfer.import.conflict')" :hint="conflict === 'replace' ? t('notes.transfer.import.replaceHint') : undefined">
            <UiSelect :id="id" :model-value="conflict" :aria-describedby="describedby" :options="conflictOptions" @update:model-value="conflict = $event as ObsidianConflict" />
          </UiField>
          <div class="flex flex-col gap-2">
            <div v-if="preview.files">
              <UiCheck v-model="attachments" :label="t('notes.transfer.import.attachments')" />
              <p class="ml-6 text-xs text-faint">{{ t("notes.transfer.import.attachmentsHint") }}</p>
            </div>
            <div v-if="preview.isVault">
              <UiCheck v-model="settings" :label="t('notes.transfer.import.settings')" />
              <p class="ml-6 text-xs text-faint">{{ t("notes.transfer.import.settingsHint") }}</p>
            </div>
          </div>
          <TransferIssues :issues="preview.issues" :more="preview.moreIssues" />
        </template>
      </template>
    </form>
    <template #footer>
      <template v-if="report">
        <button type="button" class="btn" @click="emit('close')">{{ t("common.close") }}</button>
        <button type="button" class="btn btn-primary" @click="show">{{ t("notes.transfer.import.open") }}</button>
      </template>
      <template v-else>
        <button type="button" class="btn" @click="busy ? cancel() : emit('close')">{{ t("common.cancel") }}</button>
        <button type="submit" form="obsidian-form" class="btn btn-primary" :disabled="!ready">{{ t("notes.transfer.import.run") }}</button>
      </template>
    </template>
  </UiDialog>
</template>
