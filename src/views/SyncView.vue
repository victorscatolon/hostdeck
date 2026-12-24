<script setup lang="ts">
import { open, save } from "@tauri-apps/plugin-dialog";
import { Laptop, RefreshCw } from "@lucide/vue";
import { computed, onMounted, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import SyncProviderForm from "@/components/SyncProviderForm.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import UiSwitch from "@/components/ui/UiSwitch.vue";
import ViewPage from "@/components/ViewPage.vue";
import type { SyncConflict } from "@/ipc/bindings/SyncConflict";
import type { SyncDevice } from "@/ipc/bindings/SyncDevice";
import * as ipc from "@/ipc/commands";
import { formatDate } from "@/lib/format";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import { useSync } from "@/stores/sync";
import { useUi } from "@/stores/ui";
const i18n = useI18n();
const { t } = i18n;
const te = (key: string) => i18n.te(key);
const sync = useSync();
const ui = useUi();
const { busy, error, submit } = useSubmit();
const devices = ref<SyncDevice[]>([]);
const conflicts = shallowRef<SyncConflict[]>([]);
const dialog = ref<"setup" | "join" | null>(null);
const enabled = computed(() => sync.status !== null && sync.status.phase.state !== "off");
const phase = computed(() => sync.status?.phase ?? { state: "off" as const });

async function load() {
  if (!sync.status) await sync.load();
  conflicts.value = await ipc.syncConflicts();
  devices.value = enabled.value ? await ipc.syncDevices() : [];
}
onMounted(() => submit(load));
// Cada ciclo concluído pode trazer dispositivos e conflitos novos.
watch(() => [phase.value.state, sync.status?.lastSync, dialog.value], () => phase.value.state !== "syncing" && submit(load));

const syncNow = () => submit(ipc.syncNow);
async function disable() {
  if (await ui.confirm({ title: t("sync.disableTitle"), body: t("sync.disableBody"), confirmLabel: t("sync.disable") })) await submit(async () => { await ipc.syncDisable(); await sync.load(); });
}
async function includeSecrets(on: boolean) {
  if (on && !(await ui.confirm({ title: t("sync.secretsTitle"), body: t("sync.secretsBody"), confirmLabel: t("sync.secretsConfirm") }))) return;
  await submit(async () => { await ipc.syncSetIncludeSecrets(on); await sync.load(); });
}
async function removeDevice(d: SyncDevice) {
  if (await ui.confirm({ title: t("sync.removeTitle", { name: d.name }), body: t("sync.removeBody"), confirmLabel: t("sync.remove"), danger: true })) await submit(async () => { await ipc.syncRemoveDevice(d.id); await load(); });
}
async function rotate() {
  const password = await ui.prompt({ title: t("sync.rotateTitle"), label: t("vault.password"), hint: t("sync.rotateBody"), password: true, confirmLabel: t("sync.rotate") });
  if (password) await submit(async () => { await ipc.syncRotateKey(password); ui.ok(t("sync.rotated")); });
}
const show = (v: unknown) => (v === null ? t("sync.hidden") : typeof v === "string" ? v || t("sync.blank") : JSON.stringify(v));
const fieldName = (c: SyncConflict) => (te(`field.${c.field}`) ? t(`field.${c.field}`) : c.field);
const resolve = (c: SyncConflict, restore: boolean) => submit(async () => {
  await (restore ? ipc.syncRestoreConflict(c.id) : ipc.syncDismissConflict(c.id));
  conflicts.value = conflicts.value.filter((x) => x.id !== c.id);
  if (restore) await useEntities().reloadKinds([c.kind]);
});
async function exportBackup() {
  const path = await save({ defaultPath: `hostdeck-${new Date().toISOString().slice(0, 10)}.hostdeck`, filters: [{ name: "Hostdeck", extensions: ["hostdeck"] }] });
  if (!path) return;
  const password = await ui.prompt({ title: t("backup.export"), label: t("backup.password"), hint: t("backup.passwordHint"), password: true, confirmLabel: t("backup.export") });
  if (password) await submit(async () => { await ipc.backupExport(path, password); ui.ok(t("backup.exported"), path); });
}
async function importBackup() {
  const path = await open({ multiple: false, filters: [{ name: "Hostdeck", extensions: ["hostdeck"] }, { name: "*", extensions: ["*"] }] });
  if (!path) return;
  const password = await ui.prompt({ title: t("backup.import"), label: t("backup.password"), hint: t("backup.importHint"), password: true, confirmLabel: t("backup.import") });
  if (password) await submit(async () => { await ipc.backupImport(path, password); await useEntities().loadAll(); ui.ok(t("backup.imported")); });
}
</script>
<template>
  <ViewPage :title="t('nav.sync')" :body="t('sync.body')" :width="800">
    <UiError v-if="error" class="mb-4" :error="error" inline />
    <section v-if="!enabled" class="border-y border-line py-5">
      <h2 class="font-semibold">{{ t("sync.offTitle") }}</h2><p class="mt-0.5 max-w-[62ch] text-muted">{{ t("sync.offBody") }}</p>
      <div class="mt-3 flex gap-2"><button type="button" class="btn btn-primary" @click="dialog = 'setup'">{{ t("sync.setup") }}</button><button type="button" class="btn" @click="dialog = 'join'">{{ t("sync.joinExisting") }}</button></div>
    </section>
    <template v-else>
      <section class="border-y border-line py-4">
        <div class="flex items-center gap-3">
          <div class="min-w-0 flex-1"><p class="flex items-center gap-2 font-semibold"><UiSpinner v-if="phase.state === 'syncing'" />{{ t(`sync.phase.${phase.state}`) }}</p>
            <p class="text-muted">{{ sync.status?.provider }}<template v-if="sync.status?.lastSync"> · {{ t("sync.last", { date: formatDate(sync.status.lastSync) }) }}</template><template v-if="sync.status?.pendingOps"> · {{ t("status.pending", { n: sync.status.pendingOps }, sync.status.pendingOps) }}</template></p></div>
          <button type="button" class="btn btn-primary" :disabled="busy || phase.state === 'syncing'" @click="syncNow"><RefreshCw :size="13" aria-hidden="true" />{{ t("sync.now") }}</button>
          <button type="button" class="btn" @click="dialog = 'setup'">{{ t("sync.switch") }}</button><button type="button" class="btn btn-quiet" @click="disable">{{ t("sync.disable") }}</button>
        </div>
        <UiError v-if="phase.state === 'failed'" class="mt-3" :error="phase.error" inline @retry="syncNow" />
      </section>
      <section class="border-b border-line py-4"><UiSwitch :model-value="sync.status?.includeSecrets ?? false" :label="t('sync.includeSecrets')" :hint="t('sync.includeSecretsHint')" @update:model-value="includeSecrets" /></section>
      <section class="border-b border-line py-4">
        <h2 class="font-semibold">{{ t("sync.devices") }}</h2><p class="mb-2 max-w-[62ch] text-muted">{{ t("sync.devicesBody") }}</p>
        <ul><li v-for="d in devices" :key="d.id" class="flex h-10 items-center gap-3"><Laptop :size="15" class="text-faint" aria-hidden="true" /><span class="min-w-0 flex-1 truncate">{{ d.name }}<span v-if="d.current" class="ml-2 text-xs text-accent">{{ t("sync.thisDevice") }}</span><span class="block text-xs text-muted">{{ d.platform }} · {{ t("sync.seen", { date: formatDate(d.lastSeen) }) }}</span></span><button v-if="!d.current" type="button" class="btn" :disabled="busy" @click="removeDevice(d)">{{ t("sync.remove") }}</button></li></ul>
        <div class="mt-3 flex items-center gap-4"><p class="flex-1 text-xs text-muted">{{ t("sync.rotateHint") }}</p><button type="button" class="btn" :disabled="busy" @click="rotate">{{ t("sync.rotate") }}</button></div>
      </section>
    </template>
    <section v-if="conflicts.length" class="border-b border-line py-4">
      <h2 class="font-semibold">{{ t("sync.conflicts", { n: conflicts.length }, conflicts.length) }}</h2><p class="mb-3 max-w-[62ch] text-muted">{{ t("sync.conflictsBody") }}</p>
      <ul class="flex flex-col gap-3"><li v-for="c in conflicts" :key="c.id">
        <p class="mb-1 flex items-center gap-2"><span class="font-medium">{{ c.entityName }}</span><span class="text-muted">{{ fieldName(c) }}</span><span class="flex-1" /><span class="text-xs text-faint">{{ c.losingDevice }} · {{ formatDate(c.detectedAt) }}</span></p>
        <div class="grid grid-cols-[1fr_1fr_auto] items-center gap-3"><div class="min-w-0 rounded-md bg-panel px-2.5 py-1.5"><span class="block text-xs text-muted">{{ t("sync.current") }}</span><span class="selectable line-clamp-3 font-mono text-xs [overflow-wrap:anywhere]">{{ show(c.winningValue) }}</span></div><div class="min-w-0 rounded-md bg-panel px-2.5 py-1.5"><span class="block text-xs text-muted">{{ t("sync.discarded") }}</span><span class="selectable line-clamp-3 font-mono text-xs [overflow-wrap:anywhere]">{{ show(c.losingValue) }}</span></div><div class="flex gap-1.5"><button type="button" class="btn" :disabled="busy" @click="resolve(c, true)">{{ t("sync.restore") }}</button><button type="button" class="btn btn-quiet" :disabled="busy" @click="resolve(c, false)">{{ t("sync.keep") }}</button></div></div>
      </li></ul>
    </section>
    <section class="py-4"><h2 class="font-semibold">{{ t("backup.title") }}</h2><p class="max-w-[62ch] text-muted">{{ t("backup.body") }}</p><div class="mt-3 flex gap-2"><button type="button" class="btn" :disabled="busy" @click="exportBackup">{{ t("backup.export") }}</button><button type="button" class="btn" :disabled="busy" @click="importBackup">{{ t("backup.import") }}</button></div></section>
    <SyncProviderForm v-if="dialog" :join="dialog === 'join'" :switching="enabled" @close="dialog = null" />
  </ViewPage>
</template>
