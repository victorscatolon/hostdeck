<script setup lang="ts">
import { Copy, Eye, EyeOff } from "@lucide/vue";
import { computed, onScopeDispose, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import { credentialTotp, credentialTotpCopy } from "@/ipc/commands";
import { copySecret, readingSecret } from "@/lib/credentials";
import { useEphemeral } from "@/lib/use-ephemeral";
/** `shown` is false with the pane hidden or the vault locked: the code is forgotten and the timer stops. */
const props = defineProps<{ secretId: string; name: string; shown: boolean }>();
const { t } = useI18n();
const { value: totp, load, drop } = useEphemeral<{ code: string; until: number }>(() => props.shown);
const now = ref(0);
const left = computed(() => (totp.value ? Math.max(0, Math.ceil((totp.value.until - now.value) / 1000)) : 0));
const spaced = computed(() => {
  const code = totp.value?.code ?? "";
  const half = Math.ceil(code.length / 2);
  return `${code.slice(0, half)} ${code.slice(half)}`;
});
let loading = false;
async function fetchCode() {
  if (loading) return;
  loading = true;
  try {
    const read = await readingSecret(() =>
      load(async () => {
        const { code, remainingSecs } = await credentialTotp(props.secretId);
        now.value = Date.now();
        // The core counts whole seconds of the same clock.
        return { code, until: (Math.floor(now.value / 1000) + remainingSecs) * 1000 };
      }),
    );
    if (!read) drop();
  } catch (e) {
    drop();
    throw e;
  } finally {
    loading = false;
  }
}
let timer: ReturnType<typeof setInterval> | undefined;
const stop = () => clearInterval(timer);
watch(() => totp.value !== null, (on) => {
  stop();
  if (!on) return;
  timer = setInterval(() => {
    now.value = Date.now();
    if (totp.value && now.value >= totp.value.until) void fetchCode();
  }, 250);
});
onScopeDispose(stop);
watch(() => props.secretId, drop);
</script>
<template>
  <span role="group" class="secret-chip" :aria-label="t('credential.totp')">
    <span class="text-muted">{{ t("credential.totp") }}</span>
    <template v-if="totp">
      <output class="selectable ml-1.5 font-mono text-sm font-semibold tabular-nums" data-test="totp">{{ spaced }}</output>
      <span class="ml-1.5 min-w-7 text-right tabular-nums text-muted" role="timer" :aria-label="t('credential.totpLeft', { n: left }, left)">{{ left }} s</span>
    </template>
    <IconButton :icon="totp ? EyeOff : Eye" :size="13" :label="t(totp ? 'credential.hideTotp' : 'credential.showTotp', { name })" @click="totp ? drop() : fetchCode()" />
    <IconButton :icon="Copy" :size="13" :label="t('credential.copyTotp', { name })" @click="copySecret(() => credentialTotpCopy(secretId))" />
  </span>
</template>
