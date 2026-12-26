<script setup lang="ts">
import { Pencil, Trash2 } from "@lucide/vue";
import { useI18n } from "vue-i18n";
import TokenExpiry from "@/components/accounts/TokenExpiry.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import { deleteAccount, healthOf, KIND_ICONS, KIND_NAMES } from "@/lib/forge/accounts";
import { useForge } from "@/stores/forge";
import { useUi } from "@/stores/ui";

defineProps<{ accounts: ForgeAccount[] }>();
const { t } = useI18n();
const ui = useUi();
const forge = useForge();
const stateOf = (a: ForgeAccount) => {
  const health = healthOf(forge.errorOf(a.id));
  return health === "ok" && forge.loadedAt(a.id) === null ? "waiting" : health;
};
</script>
<template>
  <ul class="border-t border-line">
    <li v-for="a in accounts" :key="a.id" class="flex items-center gap-3 border-b border-line py-2">
      <component :is="KIND_ICONS[a.kind]" :size="18" :stroke-width="1.5" class="shrink-0 text-muted" aria-hidden="true" />
      <div class="min-w-0 flex-1">
        <p class="flex items-baseline gap-2"><span class="truncate font-semibold">{{ a.name }}</span><span class="shrink-0 text-xs text-muted">{{ KIND_NAMES[a.kind] }}</span></p>
        <p class="truncate font-mono text-xs text-muted">{{ a.url }}</p>
      </div>
      <span class="flex shrink-0 flex-col items-end text-xs"><span :class="stateOf(a) === 'refused' || stateOf(a) === 'failed' ? 'text-danger' : 'text-muted'">{{ t(`forge.health.${stateOf(a)}`) }}</span><TokenExpiry :date="a.tokenExpiresOn" /></span>
      <IconButton :icon="Pencil" :size="14" :label="t('forge.account.edit', { name: a.name })" @click="ui.open('forgeAccount', { value: a })" />
      <IconButton :icon="Trash2" :size="14" :label="t('forge.account.deleteOf', { name: a.name })" @click="deleteAccount(a).catch(ui.fail)" />
    </li>
  </ul>
</template>
