<script setup lang="ts">
import { Fingerprint, KeyRound } from "@lucide/vue";
import { save } from "@/lib/dialog";
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import { fileWriteText } from "@/ipc/commands";
import symbol from "../../docs/brand/portopus-symbol.svg";
import { copyText } from "@/lib/clipboard";
import { toAppError } from "@/lib/errors";
import { isAndroid } from "@/lib/platform";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";

const vault = useVault();
const ui = useUi();
const { t } = useI18n();

type Mode = "loading" | "create" | "unlock" | "recover" | "kit";
const recovering = ref(false);
const mode = computed<Mode>(() => {
  if (vault.pendingKit) return "kit";
  if (!vault.status) return "loading";
  if (vault.status.state === "missing") return "create";
  return recovering.value ? "recover" : "unlock";
});

const password = ref("");
const repeat = ref("");
const kit = ref("");
const saved = ref(false);
const busy = ref(false);
const error = ref<AppError | null>(null);
const first = ref<HTMLInputElement | HTMLTextAreaElement | null>(null);

const MIN = 10;
const tooShort = computed(() => mode.value !== "unlock" && password.value !== "" && password.value.length < MIN);
const mismatch = computed(() => repeat.value !== "" && repeat.value !== password.value);
const canSubmit = computed(() => {
  if (busy.value || !password.value) return false;
  if (mode.value === "unlock") return true;
  return !tooShort.value && repeat.value === password.value && (mode.value === "create" || kit.value.trim() !== "");
});

watch(
  mode,
  async () => {
    password.value = repeat.value = kit.value = "";
    error.value = null;
    saved.value = false;
    await nextTick();
    if (isAndroid && mode.value === "unlock" && vault.status?.keychainEnabled) return void askBiometrics();
    first.value?.focus();
  },
  { immediate: true },
);

async function attempt(action: () => Promise<void>) {
  if (busy.value) return;
  busy.value = true;
  error.value = null;
  try {
    await action();
    recovering.value = false;
  } catch (e) {
    const failure = toAppError(e);
    if (failure.code !== "cancelled") error.value = failure;
  } finally {
    busy.value = false;
  }
}
/** Once each time the app is on the screen with the vault locked; giving up leaves the password. */
async function askBiometrics() {
  if (document.hidden) return document.addEventListener("visibilitychange", askBiometrics, { once: true });
  if (mode.value === "unlock") await attempt(vault.unlockKeychain);
}
onBeforeUnmount(() => document.removeEventListener("visibilitychange", askBiometrics));
const submit = () => {
  if (!canSubmit.value) return;
  const pass = password.value;
  void attempt(() =>
    mode.value === "create" ? vault.create(pass) : mode.value === "recover" ? vault.recover(kit.value.trim(), pass) : vault.unlock(pass),
  );
};
async function copyKit() {
  await copyText(vault.pendingKit ?? "");
  ui.ok(t("vault.kitCopied"));
}
async function saveKit() {
  const path = await save({ defaultPath: "portopus-recovery-kit.txt" });
  if (!path || !vault.pendingKit) return;
  await fileWriteText({ side: { type: "local" }, path }, `${t("vault.kitFileHeader")}\n\n${vault.pendingKit}\n`, null);
  ui.ok(t("vault.kitSaved"));
}
</script>
<template>
  <main class="grid h-full grid-rows-[1fr_auto_1.4fr] justify-items-center overflow-auto bg-bg px-6">
    <div />
    <div class="w-full max-w-[380px] py-8" :class="mode === 'kit' && 'max-w-[480px]'">
      <div class="mb-6 flex items-center gap-2 text-muted">
        <img :src="symbol" class="h-6" alt="" />
        <span class="font-semibold text-text">Portopus</span>
      </div>

      <div v-if="mode === 'loading'">
        <UiError v-if="vault.loadError" :error="vault.loadError" inline @retry="vault.refresh" />
        <p v-else class="flex items-center gap-2 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
      </div>

      <section v-else-if="mode === 'kit'">
        <h1 class="text-xl font-semibold">{{ t("vault.kitTitle") }}</h1>
        <p class="mt-2 text-muted">{{ t("vault.kitBody") }}</p>
        <pre class="my-4 whitespace-pre-wrap break-all rounded-md border border-edge bg-raised p-4 font-mono text-base leading-relaxed" data-test="kit">{{ vault.pendingKit }}</pre>
        <div class="flex gap-2">
          <button type="button" class="btn" @click="saveKit">{{ t("vault.kitSave") }}</button>
          <button type="button" class="btn" @click="copyKit">{{ t("common.copy") }}</button>
        </div>
        <p class="mt-4 border-t border-line pt-4">{{ t("vault.kitWarning") }}</p>
        <UiCheck v-model="saved" class="mt-3" :label="t('vault.kitConfirm')" />
        <button type="button" class="btn btn-primary mt-4 w-full" :disabled="!saved" @click="vault.pendingKit = null">{{ t("vault.continue") }}</button>
      </section>

      <form v-else @submit.prevent="submit">
        <h1 class="text-xl font-semibold">{{ t(`vault.${mode}Title`) }}</h1>
        <p class="mb-5 mt-2 text-muted">{{ t(`vault.${mode}Body`) }}</p>
        <div class="flex flex-col gap-3">
          <UiField v-if="mode === 'recover'" v-slot="{ id }" :label="t('vault.kit')">
            <textarea :id="id" ref="first" v-model="kit" rows="3" class="field font-mono" autocomplete="off" spellcheck="false" />
          </UiField>
          <UiField v-slot="{ id, invalid, describedby }" :label="t(mode === 'unlock' ? 'vault.password' : 'vault.newPassword')" :error="tooShort ? t('vault.tooShort', { n: MIN }) : null">
            <input v-if="mode === 'recover'" :id="id" v-model="password" type="password" class="field h-8" autocomplete="new-password" :aria-invalid="invalid" :aria-describedby="describedby" />
            <input v-else :id="id" ref="first" v-model="password" type="password" class="field h-8" :autocomplete="mode === 'unlock' ? 'current-password' : 'new-password'" :aria-invalid="invalid" :aria-describedby="describedby" />
          </UiField>
          <UiField v-if="mode !== 'unlock'" v-slot="{ id, invalid, describedby }" :label="t('vault.repeat')" :error="mismatch ? t('vault.mismatch') : null">
            <input :id="id" v-model="repeat" type="password" class="field h-8" autocomplete="new-password" :aria-invalid="invalid" :aria-describedby="describedby" />
          </UiField>
          <UiError v-if="error" :error="error" inline />
          <button type="submit" class="btn btn-primary h-8" :disabled="!canSubmit">
            <UiSpinner v-if="busy" />{{ t(`vault.${mode}Submit`) }}
          </button>
          <button v-if="mode === 'unlock' && vault.status?.keychainEnabled" type="button" class="btn h-8" :disabled="busy" @click="attempt(vault.unlockKeychain)">
            <component :is="isAndroid ? Fingerprint : KeyRound" :size="14" aria-hidden="true" />{{ t(isAndroid ? "device.useBiometrics" : "vault.useKeychain") }}
          </button>
        </div>
        <button v-if="mode === 'unlock'" type="button" class="mt-4 text-accent underline-offset-2 hover:underline" @click="recovering = true">{{ t("vault.forgot") }}</button>
        <button v-if="mode === 'recover'" type="button" class="mt-4 text-accent underline-offset-2 hover:underline" @click="recovering = false">{{ t("vault.backToUnlock") }}</button>
      </form>
    </div>
    <div />
  </main>
</template>
