<script setup lang="ts">
import { Plus, Trash2, WandSparkles } from "@lucide/vue";
import { computed, nextTick, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import PasswordGenerator from "@/components/credentials/PasswordGenerator.vue";
import SecretInput from "@/components/SecretInput.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSwitch from "@/components/ui/UiSwitch.vue";
import UiTags from "@/components/ui/UiTags.vue";
import type { Credential } from "@/ipc/bindings/Credential";
import type { CredentialKind } from "@/ipc/bindings/CredentialKind";
import { credentialTotpCheck } from "@/ipc/commands";
import { credentialDraft, isBlank, newField, removeField, saveCredential } from "@/lib/credentials";
import { isCode } from "@/lib/errors";
import { groupOptions } from "@/lib/options";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
const props = defineProps<{ value: Credential }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const entities = useEntities();
const { busy, error, submit } = useSubmit();
const KINDS: CredentialKind[] = ["token", "apiKey", "password", "privateKey", "other"];
const kinds = computed(() => KINDS.map((value) => ({ value, label: t(`credential.kinds.${value}`) })));
const projects = groupOptions(() => "credential");
const tags = computed(() => [...new Set(entities.lists.credential.flatMap((c) => c.tags))].sort((a, b) => a.localeCompare(b)));

const form = reactive<Credential>({ ...props.value, tags: [...props.value.tags] });
const draft = reactive(credentialDraft(props.value));
const fields = computed(() => draft.fields.filter((f) => !f.removed));
const multiline = computed(() => form.kind === "privateKey" || form.kind === "other");
const generating = ref(false);
const touched = ref(false);
const totpInvalid = ref(false);
const failure = ref<HTMLElement | null>(null);
const body = ref<HTMLFormElement | null>(null);
watch(() => draft.totp, () => (totpInvalid.value = false));
// The form is taller than the dialog: an error at the end would go unnoticed.
watch(error, (e) => e && void nextTick(() => failure.value?.scrollIntoView({ block: "nearest" })));
const unlabelled = (label: string) => touched.value && !label.trim();

function use(password: string) {
  draft.value = { ...draft.value, value: password };
  generating.value = false;
}
async function addField() {
  draft.fields.push(newField());
  await nextTick();
  [...(body.value?.querySelectorAll<HTMLElement>("[data-field-label]") ?? [])].at(-1)?.focus();
}
async function showInvalid() {
  await nextTick();
  body.value?.querySelector<HTMLElement>("[aria-invalid=true]")?.focus();
}
/** The core is the one that knows the format of the key. */
async function totpAccepted() {
  draft.totp.value = draft.totp.value.trim();
  if (!draft.totp.value) return true;
  try {
    await credentialTotpCheck(draft.totp.value);
    return true;
  } catch (e) {
    if (!isCode(e, "invalidInput")) throw e;
    totpInvalid.value = true;
    return false;
  }
}
const save = () => {
  touched.value = true;
  if (!form.name.trim() || fields.value.some((f) => !f.label.trim() && !isBlank(f))) return void showInvalid();
  void submit(async () => {
    if (!(await totpAccepted())) return;
    const base = { ...form, name: form.name.trim(), username: form.username.trim(), url: form.url.trim(), expiresAt: form.expiresAt || null };
    await saveCredential(base, draft, (c) => entities.save("credential", c));
    emit("close");
  }).then(() => (totpInvalid.value ? showInvalid() : undefined));
};
</script>
<template>
  <UiDialog :title="t(value.id ? 'credential.edit' : 'credential.new')" :width="640" @close="$emit('close')">
    <form id="credential-form" ref="body" class="flex flex-col gap-3" @submit.prevent="save">
      <div class="grid grid-cols-2 gap-x-4 gap-y-3">
        <UiField v-slot="{ id, invalid, describedby }" :label="t('common.name')" :error="unlabelled(form.name) ? t('form.required') : null"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" :aria-invalid="invalid" :aria-describedby="describedby" /></UiField>
        <UiField v-slot="{ id }" :label="t('credential.kind')"><UiSelect :id="id" :model-value="form.kind" :options="kinds" @update:model-value="form.kind = $event as CredentialKind" /></UiField>
        <UiField v-slot="{ id }" :label="t('host.username')" optional><input :id="id" v-model="form.username" type="text" class="field font-mono" autocomplete="off" spellcheck="false" /></UiField>
        <UiField v-slot="{ id }" :label="t('credential.url')" optional><input :id="id" v-model="form.url" type="text" class="field" autocomplete="off" spellcheck="false" /></UiField>
      </div>

      <div>
        <UiField v-slot="{ id }" :label="t('credential.value')" optional><SecretInput :id="id" v-model="draft.value" :multiline="multiline" /></UiField>
        <button v-if="form.kind !== 'privateKey'" type="button" class="btn btn-quiet mt-1 -ml-2.5 text-accent" :aria-expanded="generating" @click="generating = !generating"><WandSparkles :size="13" aria-hidden="true" />{{ t("generator.title") }}</button>
        <PasswordGenerator v-if="generating && form.kind !== 'privateKey'" @use="use" />
      </div>

      <section class="border-t border-line pt-3" :aria-label="t('credential.fields')">
        <h3 class="font-semibold">{{ t("credential.fields") }}</h3>
        <p class="mb-2 text-xs text-faint">{{ t("credential.fieldsHint") }}</p>
        <div v-for="(f, i) in fields" :key="f.id" role="group" class="mb-2.5 grid grid-cols-[minmax(0,2fr)_minmax(0,3fr)_auto] items-start gap-x-3" :aria-label="f.label || t('credential.fieldNumber', { n: i + 1 })">
          <UiField v-slot="{ id, invalid, describedby }" :label="t('common.name')" :error="unlabelled(f.label) && !isBlank(f) ? t('form.required') : null"><input :id="id" v-model="f.label" type="text" data-field-label class="field" autocomplete="off" :aria-invalid="invalid" :aria-describedby="describedby" /></UiField>
          <!-- Recovery codes come one per line, which a single-line field would join. -->
          <UiField v-slot="{ id }" :label="t('credential.value')"><SecretInput :id="id" v-model="f.secret" multiline :rows="2" keep /></UiField>
          <IconButton class="mt-5" :icon="Trash2" :size="14" :label="t('common.removeItem', { name: f.label || t('credential.fieldNumber', { n: i + 1 }) })" @click="removeField(f)" />
        </div>
        <button type="button" class="btn" @click="addField"><Plus :size="13" aria-hidden="true" />{{ t("credential.addField") }}</button>
      </section>

      <section class="grid grid-cols-2 gap-x-4 gap-y-3 border-t border-line pt-3">
        <UiField v-slot="{ id, invalid, describedby }" class="col-span-2" :label="t('credential.totpKey')" optional :hint="t('credential.totpHint')" :error="totpInvalid ? t('credential.totpInvalid') : null"><SecretInput :id="id" v-model="draft.totp" :invalid="invalid" :describedby="describedby" /></UiField>
        <UiField v-slot="{ id }" :label="t('project.label')"><UiSelect :id="id" :model-value="form.groupId ?? ''" :options="projects" @update:model-value="form.groupId = $event || null" /></UiField>
        <UiField v-slot="{ id }" :label="t('credential.expiresAt')" optional><input :id="id" v-model="form.expiresAt" type="date" max="9999-12-31" class="field" /></UiField>
        <UiField v-slot="{ id }" class="col-span-2" :label="t('common.tags')" optional><UiTags :id="id" v-model="form.tags" :suggestions="tags" /></UiField>
        <UiField v-slot="{ id, describedby }" class="col-span-2" :label="t('host.notes')" optional :hint="t('credential.notesHint')"><textarea :id="id" v-model="form.notes" rows="3" class="field" :aria-describedby="describedby" /></UiField>
        <UiSwitch v-model="form.favorite" class="col-span-2" :label="t('credential.favorite')" :hint="t('credential.favoriteHint')" />
      </section>
      <div v-if="error" ref="failure"><UiError :error="error" inline /></div>
    </form>
    <template #footer>
      <button type="button" class="btn" @click="$emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="credential-form" class="btn btn-primary" :disabled="busy">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
