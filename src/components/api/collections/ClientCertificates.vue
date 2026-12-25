<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { Plus, Trash2 } from "@lucide/vue";
import { useI18n } from "vue-i18n";
import SecretField from "@/components/api/fields/SecretField.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { ApiClientCert } from "@/ipc/bindings/ApiClientCert";
import { newApiClientCert } from "@/lib/api/collections/defaults";
/** Client certificates, each one for the servers of its address. */
const model = defineModel<ApiClientCert[]>({ required: true });
const { t } = useI18n();
type PathKey = "certPath" | "keyPath" | "pfxPath";
const update = (i: number, patch: Partial<ApiClientCert>) => (model.value = model.value.map((c, at) => (at === i ? { ...c, ...patch } : c)));
const kindOf = (c: ApiClientCert) => (c.pfxPath === null ? "pem" : "pfx");
const setKind = (i: number, kind: string) => update(i, kind === "pfx" ? { pfxPath: "", certPath: null, keyPath: null } : { pfxPath: null });
const pathsOf = (c: ApiClientCert): PathKey[] => (kindOf(c) === "pfx" ? ["pfxPath"] : ["certPath", "keyPath"]);
async function pick(i: number, key: PathKey) {
  const path = await open({ multiple: false, title: t(`api.shell.collection.${key}`) });
  if (path) update(i, { [key]: path });
}
</script>
<template>
  <section>
    <h3 class="mb-1 text-xs font-medium text-muted">{{ t("api.shell.collection.clientCerts") }}</h3>
    <ul v-if="model.length" class="mb-2 rounded-md border border-line">
      <li v-for="(c, i) in model" :key="i" class="grid grid-cols-2 gap-x-4 gap-y-2.5 border-b border-line px-3 py-3 last:border-0">
        <UiField v-slot="{ id, describedby }" :label="t('api.shell.collection.certHost')" :hint="t('api.shell.collection.certHostHint')"><input :id="id" :value="c.host" type="text" class="field font-mono" spellcheck="false" placeholder="*.example.com" :aria-describedby="describedby" @input="update(i, { host: ($event.target as HTMLInputElement).value })" /></UiField>
        <div class="flex items-start gap-2">
          <UiField v-slot="{ id }" class="flex-1" :label="t('api.shell.collection.certFormat')"><UiSelect :id="id" :model-value="kindOf(c)" :options="[{ value: 'pem', label: 'PEM' }, { value: 'pfx', label: 'PFX / PKCS #12' }]" @update:model-value="setKind(i, $event)" /></UiField>
          <IconButton class="mt-5" :icon="Trash2" :size="14" :label="t('common.removeItem', { name: c.host || t('api.shell.collection.clientCert') })" @click="model = model.filter((_, at) => at !== i)" />
        </div>
        <UiField v-for="key in pathsOf(c)" :key="key" v-slot="{ id }" :label="t(`api.shell.collection.${key}`)">
          <div class="flex gap-2"><input :id="id" :value="c[key] ?? ''" type="text" class="field font-mono text-xs" spellcheck="false" @input="update(i, { [key]: ($event.target as HTMLInputElement).value })" /><button type="button" class="btn" @click="pick(i, key)">{{ t("common.browse") }}</button></div>
        </UiField>
        <UiField v-slot="{ id }" :label="t('api.shell.collection.passphrase')" optional><SecretField :id="id" :model-value="c.passphrase" @update:model-value="update(i, { passphrase: $event })" /></UiField>
      </li>
    </ul>
    <button type="button" class="btn" @click="model = [...model, newApiClientCert()]"><Plus :size="14" aria-hidden="true" />{{ t("api.shell.collection.addCert") }}</button>
  </section>
</template>
