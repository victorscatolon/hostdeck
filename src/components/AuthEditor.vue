<script lang="ts">
import type { AuthConfig } from "@/ipc/bindings/AuthConfig";
import { saveWithSecrets, secretDraft, type SecretDraft } from "@/lib/secrets";

/** State of the authentication editor, with the secrets not yet written. */
export interface AuthDraft {
  auth: AuthConfig;
  password: SecretDraft;
  key: SecretDraft;
  passphrase: SecretDraft;
  keySource: "none" | "file" | "vault";
}
export const authDraft = (auth: AuthConfig): AuthDraft => ({
  auth: { ...auth, methods: [...auth.methods] },
  password: secretDraft(auth.passwordSecretId),
  key: secretDraft(auth.keySecretId),
  passphrase: secretDraft(auth.passphraseSecretId),
  keySource: auth.keySecretId ? "vault" : auth.keyPath ? "file" : "none",
});
/** Discards what does not apply to the chosen key source and writes the rest. */
export function saveAuth<T>(d: AuthDraft, save: (auth: AuthConfig) => Promise<T>): Promise<T> {
  const drop = (s: SecretDraft): SecretDraft => ({ id: s.id, value: "", removed: true });
  const key = d.keySource === "vault" ? d.key : drop(d.key);
  const passphrase = d.keySource === "none" ? drop(d.passphrase) : d.passphrase;
  return saveWithSecrets([d.password, key, passphrase], ([passwordSecretId, keySecretId, passphraseSecretId]) =>
    save({
      methods: d.auth.methods,
      passwordSecretId,
      keySecretId,
      passphraseSecretId,
      keyPath: d.keySource === "file" ? d.auth.keyPath?.trim() || null : null,
    }),
  );
}
</script>
<script setup lang="ts">
import { ArrowDown, ArrowUp } from "@lucide/vue";
import { open } from "@/lib/dialog";
import { computed } from "vue";
import type { AuthMethodKind } from "@/ipc/bindings/AuthMethodKind";
import { fileReadText } from "@/ipc/commands";
import SecretInput from "./SecretInput.vue";
import IconButton from "./ui/IconButton.vue";
import UiCheck from "./ui/UiCheck.vue";
import UiField from "./ui/UiField.vue";
import UiSelect from "./ui/UiSelect.vue";
import { useI18n } from "vue-i18n";

/** `passwordOnly`: FTP has neither keys nor other methods. */
defineProps<{ passwordOnly?: boolean }>();
const draft = defineModel<AuthDraft>({ required: true });
const { t } = useI18n();
const ALL: AuthMethodKind[] = ["agent", "privateKey", "password", "keyboardInteractive"];
// Active ones in the order they are tried; the others below.
const methods = computed(() => [...draft.value.auth.methods, ...ALL.filter((m) => !draft.value.auth.methods.includes(m))]);
const on = (m: AuthMethodKind) => draft.value.auth.methods.includes(m);
const setMethods = (next: AuthMethodKind[]) => (draft.value.auth.methods = next);
const toggle = (m: AuthMethodKind, value: boolean) => setMethods(value ? [...draft.value.auth.methods, m] : draft.value.auth.methods.filter((x) => x !== m));
function move(m: AuthMethodKind, step: number) {
  const next = [...draft.value.auth.methods];
  const at = next.indexOf(m);
  next.splice(at, 1);
  next.splice(at + step, 0, m);
  setMethods(next);
}
const sources = computed(() => (["none", "file", "vault"] as const).map((v) => ({ value: v, label: t(`auth.keySource.${v}`) })));
async function pickKey() {
  const path = await open({ multiple: false, title: t("auth.pickKey"), keep: draft.value.keySource === "file" });
  if (!path) return;
  if (draft.value.keySource === "file") draft.value.auth.keyPath = path;
  else {
    const { content } = await fileReadText({ side: { type: "local" }, path });
    draft.value.key = { ...draft.value.key, value: content, removed: false };
  }
}
</script>
<template>
  <div class="grid grid-cols-2 gap-x-4 gap-y-3">
    <UiField v-slot="{ id }" class="col-span-2" :label="t('auth.password')" :hint="passwordOnly ? t('auth.passwordAsk') : undefined" optional><SecretInput :id="id" v-model="draft.password" /></UiField>
    <template v-if="!passwordOnly">
    <UiField v-slot="{ id }" :label="t('auth.privateKey')"><UiSelect :id="id" v-model="draft.keySource" :options="sources" /></UiField>
    <UiField v-if="draft.keySource !== 'none'" v-slot="{ id }" :label="t('auth.passphrase')" optional><SecretInput :id="id" v-model="draft.passphrase" /></UiField>
    <UiField v-if="draft.keySource === 'file'" v-slot="{ id }" class="col-span-2" :label="t('auth.keyPath')" :hint="t('auth.keyPathHint')">
      <div class="flex gap-2">
        <input :id="id" :value="draft.auth.keyPath ?? ''" type="text" class="field font-mono text-xs" spellcheck="false" placeholder="~/.ssh/id_ed25519" @input="draft.auth.keyPath = ($event.target as HTMLInputElement).value" />
        <button type="button" class="btn" @click="pickKey">{{ t("common.browse") }}</button>
      </div>
    </UiField>
    <UiField v-if="draft.keySource === 'vault'" v-slot="{ id }" class="col-span-2" :label="t('auth.keyContent')" :hint="t('auth.keyContentHint')">
      <SecretInput :id="id" v-model="draft.key" multiline placeholder="-----BEGIN OPENSSH PRIVATE KEY-----" />
      <button v-if="!draft.key.id || draft.key.removed" type="button" class="btn mt-2" @click="pickKey">{{ t("auth.importKey") }}</button>
    </UiField>
    <fieldset class="col-span-2">
      <legend class="mb-1 text-xs font-medium text-muted">{{ t("auth.order") }}</legend>
      <ol class="divide-y divide-line rounded-md border border-line">
        <li v-for="m in methods" :key="m" class="flex h-[30px] items-center gap-2 px-2.5">
          <UiCheck class="flex-1" :model-value="on(m)" :label="t(`auth.method.${m}`)" @update:model-value="toggle(m, $event === true)" />
          <template v-if="on(m)">
            <IconButton :icon="ArrowUp" :size="13" :label="t('auth.moveUp', { name: t(`auth.method.${m}`) })" :disabled="draft.auth.methods.indexOf(m) === 0" @click="move(m, -1)" />
            <IconButton :icon="ArrowDown" :size="13" :label="t('auth.moveDown', { name: t(`auth.method.${m}`) })" :disabled="draft.auth.methods.indexOf(m) === draft.auth.methods.length - 1" @click="move(m, 1)" />
          </template>
        </li>
      </ol>
    </fieldset>
    </template>
  </div>
</template>
