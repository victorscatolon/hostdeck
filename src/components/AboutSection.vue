<script setup lang="ts">
import { getVersion } from "@tauri-apps/api/app";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import { updatesEnabled } from "@/ipc/commands";
import { useSubmit } from "@/lib/use-form";
import { useTabs } from "@/stores/tabs";
import LicensesDialog from "@/dialogs/LicensesDialog.vue";
import UiError from "./ui/UiError.vue";
import UiProgress from "./ui/UiProgress.vue";
import UiSpinner from "./ui/UiSpinner.vue";

const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const licenses = ref(false);
const version = ref("");
const enabled = ref(false);
const update = shallowRef<Update | null>(null);
const state = ref<"idle" | "latest" | "available" | "installed">("idle");
const progress = ref<{ done: number; total: number } | null>(null);

// The network is only used when the person asks for the check.
const look = () =>
  submit(async () => {
    update.value = await check();
    state.value = update.value ? "available" : "latest";
  });
const install = () =>
  submit(async () => {
    progress.value = { done: 0, total: 0 };
    try {
      await update.value?.downloadAndInstall((e) => {
        if (e.event === "Started") progress.value = { done: 0, total: e.data.contentLength ?? 0 };
        else if (e.event === "Progress" && progress.value) progress.value = { ...progress.value, done: progress.value.done + e.data.chunkLength };
      });
      state.value = "installed";
    } finally {
      progress.value = null;
    }
  });
const restart = () =>
  submit(async () => {
    if (await useTabs().mayCloseAll()) await relaunch();
  });
onMounted(async () => {
  [version.value, enabled.value] = await Promise.all([getVersion(), updatesEnabled()]);
});
onBeforeUnmount(() => void update.value?.close().catch(() => undefined));
</script>
<template>
  <div class="flex items-center gap-3">
    <div class="min-w-0 flex-1">
      <p class="font-medium">Hostdeck <span class="font-mono text-xs">{{ version }}</span></p>
      <p class="text-xs text-muted" role="status">{{ enabled ? t(`settings.update.${state}`, { version: update?.version ?? "" }) : t("settings.update.disabled") }}</p>
    </div>
    <template v-if="enabled">
    <button v-if="state === 'installed'" type="button" class="btn btn-primary" :disabled="busy" @click="restart">{{ t("settings.update.restart") }}</button>
    <button v-else-if="state === 'available'" type="button" class="btn btn-primary" :disabled="busy" @click="install"><UiSpinner v-if="busy" :size="12" />{{ t("settings.update.install") }}</button>
    <button v-else type="button" class="btn" :disabled="busy" @click="look"><UiSpinner v-if="busy" :size="12" />{{ t("settings.update.check") }}</button>
    </template>
  </div>
  <UiProgress v-if="progress" :done="progress.done" :total="progress.total || null" :label="t('settings.update.install')" />
  <UiError v-if="error" :error="error" inline />
  <div class="flex items-center gap-3">
    <p class="min-w-0 flex-1 text-xs text-muted">{{ t("settings.licenses.body") }}</p>
    <button type="button" class="btn" @click="licenses = true">{{ t("settings.licenses.show") }}</button>
  </div>
  <LicensesDialog v-if="licenses" @close="licenses = false" />
</template>
