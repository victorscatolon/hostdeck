<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { SshConfigEntry } from "@/ipc/bindings/SshConfigEntry";
import { sshConfigImport, sshConfigPreview } from "@/ipc/commands";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const entities = useEntities();
const { busy, error, submit } = useSubmit();
const path = ref<string | null>(null);
const entries = ref<SshConfigEntry[] | null>(null);
const chosen = ref(new Set<string>());
const exists = (e: SshConfigEntry) => entities.lists.host.some((h) => h.name === e.alias);
const load = () =>
  submit(async () => {
    entries.value = null;
    entries.value = await sshConfigPreview(path.value);
    // Those already registered start unticked, to avoid duplicates.
    chosen.value = new Set(entries.value.filter((e) => !exists(e)).map((e) => e.alias));
  });
onMounted(load);
async function pick() {
  const file = await open({ multiple: false });
  if (!file) return;
  path.value = file;
  await load();
}
const all = computed({
  get: () => (chosen.value.size === 0 ? false : chosen.value.size === entries.value?.length ? true : ("indeterminate" as const)),
  set: (v) => (chosen.value = new Set(v ? entries.value?.map((e) => e.alias) : [])),
});
function toggle(alias: string, on: boolean) {
  const next = new Set(chosen.value);
  if (on) next.add(alias);
  else next.delete(alias);
  chosen.value = next;
}
const run = () =>
  submit(async () => {
    const hosts = await sshConfigImport(path.value, [...chosen.value]);
    await entities.reloadKinds(["host", "identity"]);
    useUi().ok(t("sshImport.done", { n: hosts.length }, hosts.length));
    emit("close");
  });
</script>
<template>
  <UiDialog :title="t('sshImport.title')" :description="t('sshImport.body')" :width="680" @close="emit('close')">
    <div class="mb-3 flex items-center gap-2">
      <span class="min-w-0 flex-1 truncate font-mono text-xs text-muted">{{ path ?? "~/.ssh/config" }}</span>
      <button type="button" class="btn" :disabled="busy" @click="pick">{{ t("sshImport.other") }}</button>
    </div>
    <UiError v-if="error" :error="error" inline @retry="load" />
    <p v-else-if="!entries" class="flex items-center gap-2 py-6 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
    <UiEmpty v-else-if="!entries.length" small :title="t('sshImport.empty')" :body="t('sshImport.emptyBody')" />
    <template v-else>
      <UiCheck v-model="all" class="mb-1.5" :label="t('sshImport.selected', { n: chosen.size, total: entries.length })" />
      <ul class="max-h-[46vh] overflow-y-auto rounded-md border border-line">
        <li v-for="e in entries" :key="e.alias" class="flex items-start gap-2.5 border-b border-line px-2.5 py-1.5 last:border-0">
          <UiCheck class="mt-px" :model-value="chosen.has(e.alias)" :aria-label="e.alias" @update:model-value="toggle(e.alias, $event === true)" />
          <div class="min-w-0 flex-1">
            <p class="flex items-center gap-2"><span class="truncate font-semibold">{{ e.alias }}</span><span v-if="exists(e)" class="text-xs text-muted">{{ t("sshImport.exists") }}</span></p>
            <p class="truncate font-mono text-xs text-muted">{{ e.user ? `${e.user}@` : "" }}{{ e.hostName }}:{{ e.port }}{{ e.identityFile ? `  ${e.identityFile}` : "" }}</p>
            <p v-if="e.proxyJump.length" class="text-xs text-muted">{{ t("sshImport.via", { hosts: e.proxyJump.join(" > ") }) }}</p>
            <p v-if="e.ignored.length" class="text-xs text-faint">{{ t("sshImport.ignored", { list: e.ignored.join(", ") }) }}</p>
          </div>
        </li>
      </ul>
    </template>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="button" class="btn btn-primary" :disabled="busy || !chosen.size" @click="run">{{ t("sshImport.run", { n: chosen.size }, chosen.size) }}</button>
    </template>
  </UiDialog>
</template>
