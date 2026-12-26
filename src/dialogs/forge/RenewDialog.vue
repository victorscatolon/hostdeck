<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import UiWarning from "@/components/ui/UiWarning.vue";
import { forgeRenewToken } from "@/ipc/commands";
import { dayFromNow } from "@/lib/accounts/expiry";
import { useSubmit } from "@/lib/use-form";
import { useSync } from "@/stores/sync";
import { useUi, type DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["forgeRenew"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const ui = useUi();
const sync = useSync();
const { busy, error, submit } = useSubmit();
/** One day less than a year: some servers count the last day too. */
const until = ref(dayFromNow(364));
const tomorrow = dayFromNow(1);
const syncs = computed(() => !!sync.status?.provider && sync.status.includeSecrets);
const lost = computed(() => error.value?.detail === "tokenNotSaved");
const advice = computed(() => {
  if (lost.value) return t("forge.renew.lost");
  return error.value?.code === "timeout" || error.value?.code === "network" ? t("forge.renew.unsure") : undefined;
});
const renew = () => {
  if (!until.value) return;
  void submit(async () => {
    const synced = await forgeRenewToken(props.account.id, until.value);
    if (syncs.value && !synced) ui.toast("info", t("forge.renew.notSynced"), t("forge.renew.notSyncedBody"));
    else ui.toast("ok", t("forge.renew.done"));
    emit("close");
  });
};
</script>
<template>
  <UiDialog :title="t('forge.renew.title', { name: account.name })" :description="t('forge.renew.body')" :strict="busy" @close="emit('close')">
    <form id="forge-renew" class="flex flex-col gap-4" @submit.prevent="renew">
      <UiField v-slot="{ id, describedby }" :label="t('forge.renew.until')" :hint="t('forge.renew.hint')"><input :id="id" v-model="until" type="date" class="field w-44!" required :min="tomorrow" :aria-describedby="describedby" /></UiField>
      <UiWarning v-if="!syncs" :title="t('forge.renew.alone')" :body="t('forge.renew.aloneBody')" />
      <UiError v-if="error" :error="error" :title="lost ? t('forge.renew.lostTitle') : undefined" :action="advice" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" :disabled="busy" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="forge-renew" class="btn btn-primary" :disabled="busy"><UiSpinner v-if="busy" />{{ t("forge.renew.go") }}</button>
    </template>
  </UiDialog>
</template>
