<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { ShieldCheck } from "@lucide/vue";
import { computed, onBeforeUnmount, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import CatalogField from "@/components/observe/CatalogField.vue";
import SecretInput from "@/components/SecretInput.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { CatalogItem } from "@/ipc/bindings/CatalogItem";
import type { CatalogKind } from "@/ipc/bindings/CatalogKind";
import type { Environment } from "@/ipc/bindings/Environment";
import type { SourceKind } from "@/ipc/bindings/SourceKind";
import type { SourceOptions } from "@/ipc/bindings/SourceOptions";
import { observeCatalogDraft, observeTest, opCancel } from "@/ipc/commands";
import { isCode } from "@/lib/errors";
import { newId } from "@/lib/layout";
import { kindName } from "@/lib/observe/dashboards";
import { newSource, requires, sendsInClear, SOURCE_FORMS, SOURCE_KINDS, tidySource, urlProblem } from "@/lib/observe/source-kinds";
import { envOptions, hostOptions } from "@/lib/options";
import { saveWithSecrets, secretDraft } from "@/lib/secrets";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import { useUi, type DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["observeSource"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const entities = useEntities();
const ui = useUi();
const saving = useSubmit();
const testing = useSubmit();
const form = reactive(newSource());
const initial = props.value ?? newSource();
Object.assign(form, { ...initial, options: { ...initial.options } });
const chosen = ref(!!props.value);
const secret = ref(secretDraft(initial.secretId));
type Auth = "none" | "token" | "basic";
const auth = ref<Auth>(initial.username ? "basic" : initial.secretId ? "token" : "none");
const touched = ref(false);
const tested = ref<string | null>(null);
const spec = computed(() => SOURCE_FORMS[form.kind]);
const name = computed(() => kindName(form.kind));

function choose(kind: SourceKind) {
  const before = name.value;
  const old = form.options;
  form.kind = kind;
  form.options = { ...newSource(kind).options, orgId: old.orgId, profile: "" };
  if (!form.name.trim() || form.name === before) form.name = kindName(kind);
  chosen.value = true;
}
const authMode = computed<Auth>(() => (spec.value.auth === "optional" ? auth.value : spec.value.auth));
const authOptions = computed(() => (["none", "token", "basic"] as const).map((value) => ({ value, label: t(`observe.source.auth.${value}`) })));
const secretLabel = computed(() => (authMode.value === "basic" ? t("auth.password") : t(`observe.source.secret.${form.kind === "newRelic" ? "userKey" : form.kind === "signoz" ? "apiKey" : "token"}`)));
const hasSecret = computed(() => authMode.value !== "none" && (!!secret.value.value || (!!secret.value.id && !secret.value.removed)));

const envs = envOptions();
const hosts = hostOptions();
const routes = computed(() => [{ value: "", label: t("observe.source.direct") }, ...hosts.value]);
const regions = [{ value: "us", label: "US" }, { value: "eu", label: "EU" }];
// Accepting an address in the open is only for that address.
watch(() => [form.url, form.hostId], () => (form.allowPlainHttp = false));
watch([form, secret, auth], () => (tested.value = null), { deep: true });

const asks = (field: keyof SourceOptions) => spec.value.options.includes(field);
const optionError = (field: keyof SourceOptions) => (touched.value && missing(field) ? t("form.required") : null);
const missing = (field: keyof SourceOptions) => requires(form.kind, field) && !form.options[field].trim();
const badUrl = computed(() => (spec.value.url ? urlProblem(form.url) : null));
/** For the lists only what identifies the account matters. */
const reachable = computed(() => !badUrl.value && (spec.value.auth !== "token" || hasSecret.value));
const valid = computed(() => !!form.name.trim() && reachable.value && (authMode.value !== "basic" || !!form.username.trim()) && !spec.value.options.some(missing));

const draft = () => {
  const source = tidySource({ ...form, options: { ...form.options }, username: authMode.value === "basic" ? form.username : "" });
  return { ...source, secretId: authMode.value === "none" || secret.value.removed ? null : secret.value.id };
};
const typed = () => (authMode.value !== "none" && secret.value.value ? secret.value.value : null);
/** False when the user gives up on sending the token without encryption. */
async function allowsPlainHttp(): Promise<boolean> {
  if (form.allowPlainHttp) return true;
  const ok = await ui.confirm({ title: t("observe.source.plainTitle"), body: t("observe.source.plainBody"), confirmLabel: t("observe.source.plainConfirm"), danger: true });
  form.allowPlainHttp = ok;
  return ok;
}
const clearText = () => sendsInClear(draft(), hasSecret.value);
let current: string | null = null;
/** The core has the last word on what travels in the open. */
async function asking<T>(work: (opId: string) => Promise<T>): Promise<T | null> {
  if (clearText() && !(await allowsPlainHttp())) return null;
  const opId = (current = newId());
  try {
    return await work(opId);
  } catch (e) {
    if (form.allowPlainHttp || !isCode(e, "confirmationRequired") || !(await allowsPlainHttp())) throw e;
    return await work((current = newId()));
  } finally {
    current = null;
  }
}
onBeforeUnmount(() => current && void opCancel(current).catch(() => undefined));

const test = () => {
  touched.value = true;
  if (!valid.value) return;
  void testing.submit(async () => {
    const info = await asking((opId) => observeTest(draft(), typed(), opId));
    tested.value = info && (info.description || name.value);
  });
};
/** `null` when the form still has something to fix, or on failure, which is shown below. */
const load = (kind: CatalogKind) => async (): Promise<CatalogItem[] | null> => {
  let found: CatalogItem[] | null = null;
  if (!reachable.value) {
    touched.value = true;
    return null;
  }
  await testing.submit(async () => {
    found = await asking((opId) => observeCatalogDraft(draft(), typed(), { kind, text: "", dataSource: "" }, opId));
  });
  return found;
};
const save = () => {
  touched.value = true;
  if (!valid.value) return;
  void saving.submit(async () => {
    if (clearText() && !(await allowsPlainHttp())) return;
    const kept = authMode.value === "none" ? { ...secret.value, value: "", removed: true } : secret.value;
    await saveWithSecrets([kept], ([secretId]) => entities.save("observeSource", { ...draft(), secretId }));
    emit("close");
  });
};
async function pickCa() {
  const path = await open({ multiple: false });
  if (path) form.caCertPath = path;
}
const failure = computed(() => saving.error.value ?? testing.error.value);
const costs = computed(() => ["newRelic", "gcp", "azure", "aws"].includes(form.kind));
</script>
<template>
  <UiDialog v-if="!chosen" :title="t('observe.source.new')" :description="t('observe.source.newBody')" :width="640" @close="emit('close')">
    <ul class="grid grid-cols-[repeat(auto-fill,minmax(180px,1fr))] gap-2">
      <li v-for="k in SOURCE_KINDS" :key="k">
        <button type="button" class="flex h-full w-full items-start gap-2.5 rounded-md border border-line bg-raised px-3 py-2.5 text-left hover:border-edge hover:bg-hover" @click="choose(k)">
          <component :is="SOURCE_FORMS[k].icon" :size="18" :stroke-width="1.5" class="mt-px shrink-0 text-muted" aria-hidden="true" />
          <span class="min-w-0"><span class="block font-semibold">{{ kindName(k) }}</span><span class="block text-xs text-muted">{{ t(`observe.source.about.${k}`) }}</span></span>
        </button>
      </li>
    </ul>
  </UiDialog>
  <UiDialog v-else :title="form.id ? t('observe.source.edit', { name: initial.name }) : t('observe.source.newOf', { name })" :width="600" @close="emit('close')">
    <form id="source-form" class="flex flex-col gap-4" novalidate @submit.prevent="save">
      <p class="flex items-start gap-2 rounded-md bg-panel px-3 py-2 text-xs text-muted"><ShieldCheck :size="14" class="mt-px shrink-0" aria-hidden="true" /><span>{{ t(`observe.source.permission.${form.kind}`) }}{{ costs ? ` ${t("observe.source.costs")}` : "" }}</span></p>
      <div class="grid grid-cols-2 gap-x-4 gap-y-3">
        <UiField v-slot="{ id, invalid }" :label="t('common.name')" :error="touched && !form.name.trim() ? t('form.required') : null"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" :aria-invalid="invalid" /></UiField>
        <UiField v-slot="{ id }" :label="t('env.label')"><UiSelect :id="id" :model-value="form.environment" :options="envs" @update:model-value="form.environment = $event as Environment" /></UiField>
        <UiField v-if="spec.url" v-slot="{ id, invalid, describedby }" class="col-span-2" :label="t('observe.source.url')" :hint="t(form.hostId ? 'observe.source.urlHintHost' : 'observe.source.urlHint')" :error="touched && badUrl ? t(`observe.source.urlError.${badUrl}`) : null"><input :id="id" v-model="form.url" type="url" class="field font-mono" autocomplete="off" spellcheck="false" :placeholder="spec.url" :aria-invalid="invalid" :aria-describedby="describedby" /></UiField>
        <UiField v-if="asks('jsonPath')" v-slot="{ id, describedby }" class="col-span-2" :label="t('observe.source.jsonPath')" optional :hint="t('observe.source.jsonPathHint')"><input :id="id" v-model="form.options.jsonPath" type="text" class="field font-mono" autocomplete="off" spellcheck="false" placeholder="data.queue.0.size" :aria-describedby="describedby" /></UiField>
        <UiField v-if="form.kind === 'newRelic'" v-slot="{ id }" :label="t('observe.source.region')"><UiSelect :id="id" v-model="form.options.region" :options="regions" /></UiField>
        <template v-if="spec.auth !== 'none'">
          <UiField v-if="spec.auth === 'optional'" v-slot="{ id }" :label="t('observe.source.authLabel')" :class="authMode === 'none' && 'col-span-2'"><UiSelect :id="id" :model-value="auth" :options="authOptions" @update:model-value="auth = $event as Auth" /></UiField>
          <UiField v-if="authMode === 'basic'" v-slot="{ id, invalid }" :label="t('host.username')" :error="touched && !form.username.trim() ? t('form.required') : null"><input :id="id" v-model="form.username" type="text" class="field font-mono" autocomplete="off" spellcheck="false" :aria-invalid="invalid" /></UiField>
          <UiField v-if="authMode !== 'none'" v-slot="{ id, invalid }" :class="authMode === 'basic' || (spec.auth === 'token' && form.kind !== 'newRelic') ? 'col-span-2' : ''" :label="secretLabel" :error="touched && spec.auth === 'token' && !hasSecret ? t('form.required') : null"><SecretInput :id="id" v-model="secret" :invalid="invalid" /></UiField>
        </template>
        <CatalogField v-if="asks('accountId')" v-model="form.options.accountId" class="col-span-2" :label="t('observe.source.account')" :error="optionError('accountId')" :load="load('accounts')" />
        <CatalogField v-if="form.kind === 'aws'" v-model="form.options.profile" class="col-span-2" :label="t('observe.source.profile.aws')" optional :hint="t('observe.source.profileHint')" :load="load('accounts')" />
        <UiField v-else-if="asks('profile')" v-slot="{ id, describedby }" class="col-span-2" :label="t(`observe.source.profile.${form.kind}`)" optional :hint="t('observe.source.profileHint')"><input :id="id" v-model="form.options.profile" type="text" class="field font-mono" autocomplete="off" spellcheck="false" :aria-describedby="describedby" /></UiField>
        <CatalogField v-if="asks('projectId')" v-model="form.options.projectId" class="col-span-2" :label="t('observe.source.project')" :error="optionError('projectId')" :load="load('accounts')" />
        <CatalogField v-if="asks('subscriptionId')" v-model="form.options.subscriptionId" class="col-span-2" :label="t('observe.source.subscription')" :error="optionError('subscriptionId')" :load="load('accounts')" />
        <CatalogField v-if="asks('workspaceId')" v-model="form.options.workspaceId" class="col-span-2" :label="t('observe.source.workspace')" optional :hint="t('observe.source.workspaceHint')" :load="load('workspaces')" />
        <CatalogField v-if="form.kind === 'aws'" v-model="form.options.region" class="col-span-2" :label="t('observe.source.region')" :error="optionError('region')" :load="load('regions')" />
        <template v-if="spec.route">
          <UiField v-slot="{ id }" class="col-span-2" :label="t('observe.source.route')" :hint="form.hostId ? t('observe.source.routeHint') : undefined"><UiSelect :id="id" :model-value="form.hostId ?? ''" :options="routes" @update:model-value="form.hostId = $event || null" /></UiField>
          <UiField v-if="form.url.trim().toLowerCase().startsWith('https:') || form.caCertPath" v-slot="{ id }" class="col-span-2" :label="t('observe.source.ca')" optional :hint="t('observe.source.caHint')">
            <div class="flex gap-2"><input :id="id" :value="form.caCertPath ?? ''" type="text" class="field font-mono text-xs" spellcheck="false" @input="form.caCertPath = ($event.target as HTMLInputElement).value" /><button type="button" class="btn" @click="pickCa">{{ t("common.browse") }}</button></div>
          </UiField>
        </template>
        <UiField v-if="asks('orgId')" v-slot="{ id, describedby }" class="col-span-2" :label="t('observe.source.org')" optional :hint="t(`observe.source.orgHint.${form.kind}`)"><input :id="id" v-model="form.options.orgId" type="text" class="field font-mono" autocomplete="off" spellcheck="false" :aria-describedby="describedby" /></UiField>
      </div>
      <p v-if="form.allowPlainHttp && clearText()" class="text-xs text-danger">{{ t("observe.source.plainNote") }}</p>
      <p v-if="tested !== null" role="status" class="rounded-md bg-accent-soft px-3 py-2">{{ t("observe.source.testOk") }} <span class="font-mono text-xs">{{ tested }}</span></p>
      <UiError v-if="failure" :error="failure" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" :disabled="testing.busy.value" @click="test"><UiSpinner v-if="testing.busy.value" />{{ t("observe.source.test") }}</button>
      <button v-if="!form.id" type="button" class="btn btn-quiet" @click="chosen = false">{{ t("observe.source.otherTool") }}</button>
      <span class="flex-1" />
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="source-form" class="btn btn-primary" :disabled="saving.busy.value">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
