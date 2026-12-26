<script setup lang="ts">
import { getVersion } from "@tauri-apps/api/app";
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import LicensesDialog from "@/dialogs/LicensesDialog.vue";
import { usePrefs } from "@/stores/prefs";
import { useUi } from "@/stores/ui";
import { useUpdates } from "@/stores/updates";
import UiError from "./ui/UiError.vue";
import UiSpinner from "./ui/UiSpinner.vue";
import UiSwitch from "./ui/UiSwitch.vue";

const { t } = useI18n();
const ui = useUi();
const prefs = usePrefs();
const updates = useUpdates();
const licenses = ref(false);
const version = ref("");
onMounted(async () => {
  version.value = await getVersion();
});
</script>
<template>
  <div class="flex items-center gap-3">
    <div class="min-w-0 flex-1">
      <p class="font-medium">Portopus <span class="font-mono text-xs">{{ version }}</span></p>
      <p class="text-xs text-muted" role="status">{{ updates.enabled ? t(`update.state.${updates.state}`, { version: updates.version }) : t("update.disabled") }}</p>
    </div>
    <template v-if="updates.enabled">
      <button v-if="updates.pending" type="button" class="btn btn-primary" @click="ui.open('update', {})">{{ t("update.view") }}</button>
      <button v-else type="button" class="btn" :disabled="updates.busy" @click="updates.look"><UiSpinner v-if="updates.busy" :size="12" />{{ t("update.check") }}</button>
    </template>
  </div>
  <UiError v-if="updates.error && !updates.pending" :error="updates.error" inline />
  <UiSwitch v-if="updates.enabled" :model-value="prefs.value.checkUpdates" :label="t('update.automatic')" :hint="t('update.automaticHint')" @update:model-value="prefs.update({ checkUpdates: $event }).catch(ui.fail)" />
  <div class="flex items-center gap-3">
    <p class="min-w-0 flex-1 text-xs text-muted">{{ t("settings.licenses.body") }}</p>
    <button type="button" class="btn" @click="licenses = true">{{ t("settings.licenses.show") }}</button>
  </div>
  <LicensesDialog v-if="licenses" @close="licenses = false" />
</template>
