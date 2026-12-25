<script setup lang="ts">
import { IdCard, Pencil, Plus, Trash2 } from "@lucide/vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import ViewPage from "@/components/ViewPage.vue";
import type { Identity } from "@/ipc/bindings/Identity";
import { secretDelete } from "@/ipc/commands";
import { newIdentity } from "@/lib/defaults";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";
const { t } = useI18n();
const entities = useEntities();
const ui = useUi();
const usedBy = (i: Identity) => entities.lists.host.filter((h) => h.identityId === i.id);
async function remove(i: Identity) {
  const hosts = usedBy(i);
  if (!(await ui.confirm({ title: t("identity.deleteTitle", { name: i.name }), body: t(hosts.length ? "identity.deleteUsed" : "common.cannotUndo"), items: hosts.map((h) => h.name), confirmLabel: t("common.delete"), danger: true }))) return;
  await entities.remove("identity", i.id);
  const { passwordSecretId, keySecretId, passphraseSecretId } = i.auth;
  await Promise.allSettled([passwordSecretId, keySecretId, passphraseSecretId].flatMap((id) => (id ? [secretDelete(id)] : [])));
}
</script>
<template>
  <ViewPage :title="t('nav.identities')" :body="t('identity.body')" :empty="entities.loaded && !entities.lists.identity.length">
    <template #actions><button type="button" class="btn btn-primary" @click="ui.open('identity', { value: newIdentity() })"><Plus :size="14" aria-hidden="true" />{{ t("identity.new") }}</button></template>
    <template #empty>
      <UiEmpty fill :icon="IdCard" :title="t('identity.empty')" :body="t('identity.emptyBody')"><button type="button" class="btn btn-primary" @click="ui.open('identity', { value: newIdentity() })"><Plus :size="14" aria-hidden="true" />{{ t("identity.new") }}</button></UiEmpty>
    </template>
    <ul class="-mt-2">
      <li v-for="i in entities.lists.identity" :key="i.id" class="flex items-center gap-4 border-b border-line py-2.5">
        <div class="min-w-0 flex-1"><p class="truncate font-semibold">{{ i.name }}</p><p class="truncate text-xs text-muted"><span class="font-mono">{{ i.username }}</span> · {{ i.auth.methods.map((m) => t(`auth.method.${m}`)).join(", ") }}</p></div>
        <span class="text-xs text-muted">{{ t("identity.usedBy", { n: usedBy(i).length }, usedBy(i).length) }}</span>
        <div class="flex"><IconButton :icon="Pencil" :size="14" :label="t('common.edit')" @click="ui.open('identity', { value: i })" /><IconButton :icon="Trash2" :size="14" :label="t('common.delete')" @click="remove(i)" /></div>
      </li>
    </ul>
  </ViewPage>
</template>
