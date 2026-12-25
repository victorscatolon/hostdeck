<script setup lang="ts">
import { CalendarClock, CalendarX, Copy, ExternalLink, Eye, EyeOff, Pencil, Star, Trash2 } from "@lucide/vue";
import { openUrl } from "@tauri-apps/plugin-opener";
import { computed, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import type { Credential } from "@/ipc/bindings/Credential";
import { secretReveal } from "@/ipc/commands";
import { copyText } from "@/lib/clipboard";
import { copyValue, deleteCredential, expiryOf, readingSecret, webAddress } from "@/lib/credentials";
import { formatDay } from "@/lib/format";
import { useEphemeral } from "@/lib/use-ephemeral";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";
import CredentialTotp from "./CredentialTotp.vue";
/** `project` is only given when the list mixes several. `shown` is false with the pane hidden or the vault locked. */
const props = defineProps<{ credential: Credential; project?: string; today: string; shown: boolean }>();
const { t } = useI18n();
const entities = useEntities();
const ui = useUi();
const { value: revealed, load, drop } = useEphemeral<{ key: string; label: string; text: string }>(() => props.shown);
// The record changed, here or through the sync: what is on screen may be the old value.
watch(() => props.credential, drop);
const toggle = (key: string, label: string, id: string) =>
  revealed.value?.key === key ? drop() : void readingSecret(() => load(async () => ({ key, label, text: await secretReveal(id) })));
const link = computed(() => webAddress(props.credential.url));
const expiry = computed(() => {
  const at = props.credential.expiresAt;
  const e = expiryOf(at, props.today);
  if (!e) return null;
  const date = formatDay(at!);
  const text = e.state === "soon" ? (e.days ? t("credential.expiresIn", { n: e.days }, e.days) : t("credential.expiresToday")) : t(e.state === "expired" ? "credential.expired" : "credential.validUntil", { date });
  return { ...e, date, text };
});
async function copyUsername() {
  await copyText(props.credential.username);
  ui.ok(t("credential.usernameCopied"));
}
const toggleFavorite = () => entities.save("credential", { ...props.credential, favorite: !props.credential.favorite });
</script>
<template>
  <li class="border-b border-line py-2.5" :aria-label="credential.name">
    <div class="flex flex-wrap items-start gap-x-4 gap-y-1.5">
      <div class="min-w-0 flex-1 basis-60">
        <div class="flex min-w-0 flex-wrap items-center gap-x-2">
          <p class="max-w-full truncate font-semibold" :title="credential.name">{{ credential.name }}</p>
          <span class="shrink-0 text-xs text-muted">{{ t(`credential.kinds.${credential.kind}`) }}</span>
          <span v-if="expiry && expiry.state !== 'later'" class="inline-flex shrink-0 items-center gap-1 rounded-sm px-1.5 text-xs font-medium" :class="expiry.state === 'expired' ? 'bg-danger-soft text-danger' : 'bg-hover'" :title="expiry.date">
            <component :is="expiry.state === 'expired' ? CalendarX : CalendarClock" :size="12" aria-hidden="true" />{{ expiry.text }}
          </span>
        </div>
        <p v-if="credential.username || credential.url" class="mt-0.5 flex flex-wrap items-center gap-x-3 text-xs text-muted">
          <span v-if="credential.username" class="inline-flex min-w-0 max-w-full items-center gap-0.5">
            <span class="truncate font-mono" :title="credential.username">{{ credential.username }}</span>
            <IconButton class="size-5!" :icon="Copy" :size="12" :label="t('credential.copyUsername', { name: credential.name })" @click="copyUsername" />
          </span>
          <span v-if="credential.url" class="inline-flex min-w-0 max-w-full items-center gap-0.5">
            <span class="truncate" :title="credential.url">{{ credential.url }}</span>
            <IconButton v-if="link" class="size-5!" :icon="ExternalLink" :size="12" :label="t('credential.openUrl', { name: credential.name })" @click="openUrl(link)" />
          </span>
        </p>
        <p v-if="project || credential.tags.length || expiry?.state === 'later'" class="mt-0.5 text-xs text-faint">{{ [project, credential.tags.join(", "), expiry?.state === "later" && expiry.text].filter(Boolean).join(" · ") }}</p>
        <p v-if="credential.notes" class="mt-0.5 line-clamp-2 whitespace-pre-line text-xs text-muted" :title="credential.notes">{{ credential.notes }}</p>
      </div>
      <div class="flex shrink-0 items-center gap-0.5">
        <template v-if="credential.secretId">
          <button type="button" class="btn" :aria-label="t('credential.copyValue', { name: credential.name })" @click="copyValue(credential.secretId)"><Copy :size="13" aria-hidden="true" />{{ t("common.copy") }}</button>
          <IconButton :icon="revealed?.key === 'value' ? EyeOff : Eye" :size="14" :label="t(revealed?.key === 'value' ? 'credential.hideNamed' : 'credential.showNamed', { name: credential.name })" @click="toggle('value', t('credential.value'), credential.secretId)" />
        </template>
        <span v-else class="mr-1.5 text-xs text-faint">{{ t("credential.noValue") }}</span>
        <IconButton :icon="Star" :size="14" :class="credential.favorite && 'text-accent! [&_svg]:fill-current'" :label="t(credential.favorite ? 'common.unfavorite' : 'common.favorite')" @click="toggleFavorite" />
        <IconButton :icon="Pencil" :size="14" :label="t('credential.editNamed', { name: credential.name })" @click="ui.open('credential', { value: credential })" />
        <IconButton :icon="Trash2" :size="14" :label="t('credential.deleteNamed', { name: credential.name })" @click="deleteCredential(credential)" />
      </div>
    </div>
    <div v-if="credential.fields.length || credential.totpSecretId" class="mt-1.5 flex flex-wrap gap-1.5">
      <CredentialTotp v-if="credential.totpSecretId" :secret-id="credential.totpSecretId" :name="credential.name" :shown="shown" />
      <span v-for="f in credential.fields" :key="f.id" role="group" class="secret-chip" :aria-label="f.label">
        <span class="max-w-52 truncate text-muted" :title="f.label">{{ f.label }}</span>
        <template v-if="f.secretId">
          <IconButton :icon="revealed?.key === f.id ? EyeOff : Eye" :size="13" :label="t(revealed?.key === f.id ? 'credential.hideNamed' : 'credential.showNamed', { name: f.label })" @click="toggle(f.id, f.label, f.secretId)" />
          <IconButton :icon="Copy" :size="13" :label="t('credential.copyValue', { name: f.label })" @click="copyValue(f.secretId)" />
        </template>
        <span v-else class="px-1.5 text-faint">{{ t("credential.noValue") }}</span>
      </span>
    </div>
    <div v-if="revealed" class="mt-1.5 rounded-md bg-panel px-2 py-1.5" data-test="revealed">
      <p class="text-xs text-muted">{{ revealed.label }}</p>
      <pre class="max-h-48 overflow-auto whitespace-pre-wrap break-all font-mono text-xs">{{ revealed.text }}</pre>
    </div>
  </li>
</template>
<style>
.secret-chip {
  display: inline-flex;
  align-items: center;
  min-width: 0;
  max-width: 100%;
  height: 28px;
  padding-left: 8px;
  border: 1px solid var(--line);
  border-radius: 5px;
  font-size: 12px;
}
</style>
