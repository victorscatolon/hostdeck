<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { computed, onBeforeUnmount, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import TokenTestResult from "@/components/accounts/TokenTestResult.vue";
import TokenTutorial from "@/components/accounts/TokenTutorial.vue";
import SecretInput from "@/components/SecretInput.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ForgeKind } from "@/ipc/bindings/ForgeKind";
import type { ForgeTest } from "@/ipc/bindings/ForgeTest";
import { forgeTest, opCancel } from "@/ipc/commands";
import { isCode } from "@/lib/errors";
import { KIND_NAMES, KINDS, newAccount, sendsInClear, tidyAccount, tutorial } from "@/lib/forge/accounts";
import { newId } from "@/lib/layout";
import { urlProblem } from "@/lib/observe/source-kinds";
import { hostOptions } from "@/lib/options";
import { saveWithSecrets, secretDraft } from "@/lib/secrets";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import { useUi, type DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["forgeAccount"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const entities = useEntities();
const ui = useUi();
const saving = useSubmit();
const testing = useSubmit();
const initial = props.value ?? newAccount();
const form = reactive({ ...initial });
const secret = ref(secretDraft(initial.secretId));
const touched = ref(false);
const tested = ref<ForgeTest | null>(null);

const kinds = KINDS.map((value) => ({ value, label: value === "gitea" ? "Gitea / Forgejo" : KIND_NAMES[value] }));
const MISSING: Record<string, "missingOrg" | "missingMentions"> = { "read:org": "missingOrg", "read:notification": "missingMentions" };
function choose(kind: string) {
  const next = newAccount(kind as ForgeKind);
  if (form.name === KIND_NAMES[form.kind]) form.name = next.name;
  form.url = next.url;
  form.kind = next.kind;
}
const hosts = hostOptions();
const routes = computed(() => [{ value: "", label: t("observe.source.direct") }, ...hosts.value]);
const help = computed(() => tutorial(form.kind, form.url));
const badUrl = computed(() => urlProblem(form.url));
const hasToken = computed(() => !!secret.value.value || (!!secret.value.id && !secret.value.removed));
const valid = computed(() => !!form.name.trim() && !badUrl.value && hasToken.value);

// Accepting an address in the open is only for that address.
watch(() => [form.url, form.hostId], () => (form.allowPlainHttp = false));
watch(() => [form.kind, form.url, form.hostId, form.caCertPath, secret.value.value, secret.value.removed], () => (tested.value = null));

const draft = () => ({ ...tidyAccount({ ...form }), secretId: secret.value.removed ? null : secret.value.id });
/** False when the user gives up on sending the token without encryption. */
async function allowsPlainHttp(): Promise<boolean> {
  if (form.allowPlainHttp) return true;
  form.allowPlainHttp = await ui.confirm({ title: t("observe.source.plainTitle"), body: t("observe.source.plainBody"), confirmLabel: t("observe.source.plainConfirm"), danger: true });
  return form.allowPlainHttp;
}
let current: string | null = null;
const ask = () => forgeTest(draft(), secret.value.value || null, (current = newId()));
onBeforeUnmount(() => current && void opCancel(current).catch(() => undefined));

const test = () => {
  touched.value = true;
  if (!valid.value) return;
  void testing.submit(async () => {
    if (sendsInClear(draft()) && !(await allowsPlainHttp())) return;
    try {
      tested.value = await ask();
    } catch (e) {
      if (form.allowPlainHttp || !isCode(e, "confirmationRequired") || !(await allowsPlainHttp())) throw e;
      tested.value = await ask();
    } finally {
      current = null;
    }
  });
};
const save = () => {
  touched.value = true;
  if (!valid.value) return;
  void saving.submit(async () => {
    if (sendsInClear(draft()) && !(await allowsPlainHttp())) return;
    // A new token without a test has an unknown end; the old date would be a wrong warning.
    const tokenExpiresOn = tested.value ? tested.value.tokenExpiresOn : secret.value.value ? null : form.tokenExpiresOn;
    await saveWithSecrets([secret.value], ([secretId]) => entities.save("forgeAccount", { ...draft(), tokenExpiresOn, secretId }));
    emit("close");
  });
};
async function pickCa() {
  const path = await open({ multiple: false });
  if (path) form.caCertPath = path;
}
const failure = computed(() => saving.error.value ?? testing.error.value);
</script>
<template>
  <UiDialog :title="form.id ? t('forge.account.edit', { name: initial.name }) : t('forge.account.add')" :width="600" @close="emit('close')">
    <form id="forge-form" class="flex flex-col gap-4" novalidate @submit.prevent="save">
      <div class="grid grid-cols-2 gap-x-4 gap-y-3">
        <UiField v-slot="{ id }" :label="t('forge.account.service')"><UiSelect :id="id" :model-value="form.kind" :options="kinds" :disabled="!!form.id" @update:model-value="choose" /></UiField>
        <UiField v-slot="{ id, invalid }" :label="t('common.name')" :error="touched && !form.name.trim() ? t('form.required') : null"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" :aria-invalid="invalid" /></UiField>
        <UiField v-slot="{ id, invalid, describedby }" class="col-span-2" :label="t('forge.account.url')" :hint="t('forge.account.urlHint')" :error="touched && badUrl ? t(`observe.source.urlError.${badUrl}`) : null"><input :id="id" v-model="form.url" type="url" class="field font-mono" autocomplete="off" spellcheck="false" :aria-invalid="invalid" :aria-describedby="describedby" /></UiField>
        <UiField v-slot="{ id, invalid }" class="col-span-2" :label="t('forge.account.token')" :error="touched && !hasToken ? t('form.required') : null"><SecretInput :id="id" v-model="secret" :invalid="invalid" /></UiField>
      </div>
      <TokenTutorial :ways="help.ways" :problems="help.problems" />
      <details>
        <summary class="cursor-pointer text-muted">{{ t("forge.account.network") }}</summary>
        <div class="mt-3 flex flex-col gap-3">
          <UiField v-slot="{ id }" :label="t('observe.source.route')" :hint="t('forge.account.routeHint')"><UiSelect :id="id" :model-value="form.hostId ?? ''" :options="routes" @update:model-value="form.hostId = $event || null" /></UiField>
          <UiField v-slot="{ id }" :label="t('observe.source.ca')" optional :hint="t('observe.source.caHint')">
            <div class="flex gap-2"><input :id="id" :value="form.caCertPath ?? ''" type="text" class="field font-mono text-xs" spellcheck="false" @input="form.caCertPath = ($event.target as HTMLInputElement).value" /><button type="button" class="btn" @click="pickCa">{{ t("common.browse") }}</button></div>
          </UiField>
        </div>
      </details>
      <details>
        <summary class="cursor-pointer text-muted">{{ t("forge.notify.title") }}</summary>
        <div class="mt-3 flex flex-col items-start gap-2">
          <UiCheck v-model="form.notifyReviews" :label="t('forge.notify.reviews')" />
          <UiCheck v-model="form.notifyPipelines" :label="t('forge.notify.pipelines')" />
          <UiCheck v-model="form.notifyComments" :label="t('forge.notify.comments')" />
          <p class="text-xs text-muted">{{ t("forge.notify.hint") }}</p>
        </div>
      </details>
      <TokenTestResult v-if="tested" :user="tested.user.name || tested.user.username" :expires="tested.tokenExpiresOn" :missing="tested.missingScopes.map((s) => t(`forge.account.${MISSING[s] ?? 'missingScope'}`, { scope: s }))" />
      <UiError v-if="failure" :error="failure" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" :disabled="testing.busy.value" @click="test"><UiSpinner v-if="testing.busy.value" />{{ t("observe.source.test") }}</button>
      <span class="flex-1" />
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="forge-form" class="btn btn-primary" :disabled="saving.busy.value">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
