<script setup lang="ts">
import { ArrowLeft, ArrowRight, Trash2, TriangleAlert } from "@lucide/vue";
import { computed, onBeforeUnmount, ref } from "vue";
import { useI18n } from "vue-i18n";
import EnvBadge from "@/components/EnvBadge.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { FileEntry } from "@/ipc/bindings/FileEntry";
import type { FileRef } from "@/ipc/bindings/FileRef";
import type { FolderAction } from "@/ipc/bindings/FolderAction";
import type { FolderChange } from "@/ipc/bindings/FolderChange";
import type { SyncDirection } from "@/ipc/bindings/SyncDirection";
import { folderApply, folderCompare, opCancel } from "@/ipc/commands";
import { formatBytes, formatDate } from "@/lib/format";
import { sideName } from "@/lib/pane-info";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";

const props = defineProps<{ left: FileRef; right: FileRef }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const ui = useUi();
const { busy, error, submit } = useSubmit();
type Mode = "toRight" | "toLeft" | "both";
const mode = ref<Mode>("toRight");
const deleteExtra = ref(false);
const modes = computed(() => (["toRight", "toLeft", "both"] as const).map((v) => ({ value: v, label: t(`compare.mode.${v}`) })));
const source = computed(() => (mode.value === "toLeft" ? props.right : props.left));
const target = computed(() => (mode.value === "toLeft" ? props.left : props.right));
const env = computed(() => (target.value.side.type === "remote" ? useEntities().hostEnv(target.value.side.hostId) : "none"));

interface Row {
  change: FolderChange;
  /** The user's decision; conflicts start without an action. */
  action: FolderAction | "";
}
const rows = ref<Row[] | null>(null);
let opId = "";
const compare = () =>
  submit(async () => {
    rows.value = null;
    opId = crypto.randomUUID();
    const direction: SyncDirection = mode.value === "both" ? "both" : deleteExtra.value ? "mirrorDelete" : "mirror";
    const changes = await folderCompare(source.value, target.value, direction, opId);
    rows.value = changes.map((change) => ({ change, action: change.action === "conflict" ? "" : change.action }));
  });
function reset() {
  if (busy.value) void opCancel(opId);
  rows.value = null;
}
const chosen = computed(() => rows.value?.filter((r) => r.action !== "") ?? []);
const count = (a: Row["action"]) => chosen.value.filter((r) => r.action === a).length;
const bytes = computed(() => chosen.value.reduce((n, r) => n + ((r.action === "copyToTarget" ? r.change.source?.size : r.action === "copyToSource" ? r.change.target?.size : 0) ?? 0), 0));
const setAll = (on: boolean) => rows.value?.forEach((r) => (r.action = on && r.change.action !== "conflict" ? r.change.action : ""));
const MAX = 1000;
const describe = (e: FileEntry | null) => (e ? `${formatBytes(e.size)} · ${formatDate(e.modified)}` : t("compare.absent"));
async function apply() {
  const deletions = count("deleteInTarget");
  if (deletions && !(await ui.confirm({ title: t("compare.deleteTitle", { n: deletions }, deletions), body: t("compare.deleteBody", { name: `${sideName(target.value.side)}:${target.value.path}` }), confirmLabel: t("compare.apply"), danger: true }))) return;
  await submit(async () => {
    const { kept } = await folderApply(source.value, target.value, chosen.value.map((r) => ({ ...r.change, action: r.action as FolderAction })));
    if (kept.length) ui.toast("error", t("compare.kept", { n: kept.length }, kept.length), kept.map((k) => `${k.path}: ${k.error.message}`).join("\n"));
    ui.dockOpen = true;
    emit("close");
  });
}
onBeforeUnmount(() => {
  if (busy.value) void opCancel(opId);
});
</script>
<template>
  <UiDialog :title="t('compare.title')" :description="t('compare.body')" :width="860" :tone="env === 'production' ? 'prod' : undefined" @close="emit('close')">
    <div class="mb-3 grid grid-cols-[1fr_auto_1fr] items-center gap-3 rounded-md bg-panel px-3 py-2">
      <p class="min-w-0"><span class="block font-semibold">{{ sideName(left.side) }}</span><span class="block truncate font-mono text-xs text-muted" :title="left.path">{{ left.path }}</span></p>
      <span class="flex text-accent" aria-hidden="true"><ArrowLeft v-if="mode !== 'toRight'" :size="18" /><ArrowRight v-if="mode !== 'toLeft'" :size="18" /></span>
      <p class="min-w-0"><span class="flex items-center gap-2 font-semibold">{{ sideName(right.side) }}<EnvBadge :env="env" /></span><span class="block truncate font-mono text-xs text-muted" :title="right.path">{{ right.path }}</span></p>
    </div>
    <div class="mb-4 flex items-end gap-4">
      <UiField v-slot="{ id }" class="w-64" :label="t('compare.direction')"><UiSelect :id="id" v-model="mode" :options="modes" :disabled="busy" @update:model-value="reset" /></UiField>
      <UiCheck v-if="mode !== 'both'" v-model="deleteExtra" class="h-7" :label="t('compare.deleteExtra')" :disabled="busy" @update:model-value="reset" />
      <span class="flex-1" />
      <button type="button" class="btn" :class="!rows && 'btn-primary'" @click="busy ? reset() : compare()"><UiSpinner v-if="busy" />{{ t(busy ? "common.cancel" : "compare.run") }}</button>
    </div>
    <UiError v-if="error" class="mb-3" :error="error" inline />
    <UiEmpty v-if="rows && !rows.length" small :title="t('compare.equal')" :body="t('compare.equalBody')" />
    <template v-else-if="rows">
      <div class="mb-1.5 flex items-center gap-3 text-xs">
        <UiCheck :model-value="chosen.length === 0 ? false : chosen.length === rows.length ? true : 'indeterminate'" :label="t('compare.selected', { n: chosen.length, total: rows.length })" @update:model-value="setAll($event === true)" />
        <span class="flex-1" />
        <span class="tabular-nums text-muted">{{ t("compare.summary", { copy: count("copyToTarget") + count("copyToSource"), size: formatBytes(bytes), del: count("deleteInTarget") }) }}</span>
      </div>
      <ul class="max-h-[40vh] overflow-y-auto rounded-md border border-line">
        <li v-for="r in rows.slice(0, MAX)" :key="r.change.relativePath" class="grid grid-cols-[minmax(0,1fr)_170px_170px_auto] items-center gap-3 border-b border-line px-2.5 py-1 text-xs last:border-0">
          <UiCheck :model-value="r.action !== ''" :disabled="r.change.action === 'conflict' && r.action === ''" @update:model-value="r.action = $event === true && r.change.action !== 'conflict' ? r.change.action : ''"><span class="block truncate font-mono" :title="r.change.relativePath">{{ r.change.relativePath }}</span></UiCheck>
          <span class="truncate text-muted">{{ describe(r.change.source) }}</span>
          <span class="truncate text-muted">{{ describe(r.change.target) }}</span>
          <span class="flex w-44 items-center justify-end gap-1.5">
            <template v-if="r.change.action === 'conflict'">
              <TriangleAlert :size="13" class="text-danger" :aria-label="t('compare.conflict')" />
              <button type="button" class="btn h-[22px]! px-1.5! text-xs" :aria-pressed="r.action === 'copyToTarget'" :class="r.action === 'copyToTarget' && 'bg-accent-soft!'" @click="r.action = r.action === 'copyToTarget' ? '' : 'copyToTarget'">{{ t("compare.useSource") }}</button>
              <button type="button" class="btn h-[22px]! px-1.5! text-xs" :aria-pressed="r.action === 'copyToSource'" :class="r.action === 'copyToSource' && 'bg-accent-soft!'" @click="r.action = r.action === 'copyToSource' ? '' : 'copyToSource'">{{ t("compare.useTarget") }}</button>
            </template>
            <span v-else class="flex items-center gap-1.5" :class="r.change.action === 'deleteInTarget' && 'text-danger'"><Trash2 v-if="r.change.action === 'deleteInTarget'" :size="13" aria-hidden="true" /><ArrowRight v-else-if="(r.change.action === 'copyToTarget') === (mode !== 'toLeft')" :size="13" aria-hidden="true" /><ArrowLeft v-else :size="13" aria-hidden="true" />{{ t(`compare.action.${r.change.action}`) }}</span>
          </span>
        </li>
        <li v-if="rows.length > MAX" class="px-3 py-2 text-xs text-muted">{{ t("compare.more", { n: rows.length - MAX }) }}</li>
      </ul>
    </template>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="button" class="btn btn-primary" :disabled="busy || !chosen.length" @click="apply">{{ t("compare.applyN", { n: chosen.length }, chosen.length) }}</button>
    </template>
  </UiDialog>
</template>
