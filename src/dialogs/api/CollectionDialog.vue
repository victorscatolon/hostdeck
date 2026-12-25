<script setup lang="ts">
import { Trash2 } from "@lucide/vue";
import { computed, ref, shallowReactive } from "vue";
import { useI18n } from "vue-i18n";
import ClientCertificates from "@/components/api/collections/ClientCertificates.vue";
import VariableTable from "@/components/api/environments/VariableTable.vue";
import AuthEditor from "@/components/api/fields/AuthEditor.vue";
import ScriptsEditor from "@/components/api/fields/ScriptsEditor.vue";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiColor from "@/components/ui/UiColor.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import ApiError from "@/components/api/fields/ApiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { ApiCollection } from "@/ipc/bindings/ApiCollection";
import type { Environment } from "@/ipc/bindings/Environment";
import { apiCertificateTrust } from "@/ipc/commands";
import { openApi } from "@/lib/api/collections/actions";
import { localChanges, tidyVariables, type LocalValues } from "@/lib/api/collections/variables";
import { failApi } from "@/lib/api/errors";
import { envOptions, groupOptions, hostOptions } from "@/lib/options";
import { useSubmit } from "@/lib/use-form";
import { useApi } from "@/stores/api";
import { useUi, type DialogMap } from "@/stores/ui";
const props = defineProps<DialogMap["apiCollection"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const api = useApi();
const ui = useUi();
const { busy, error, submit } = useSubmit();
const form: ApiCollection = shallowReactive({ ...props.value });
/** Values of this computer: a new collection has none yet. */
const savedLocal: LocalValues = form.id ? (api.localOf(form.id).values.collection ?? {}) : {};
const local = ref<LocalValues>(savedLocal);
const state = () => JSON.stringify([form, local.value]);
const before = state();
const PARTS = ["general", "variables", "auth", "scripts", "connection"] as const;
const part = ref<(typeof PARTS)[number]>("general");
const trusted = computed(() => Object.entries(form.id ? api.localOf(form.id).trustedCerts : {}));
const tabs = computed(() =>
  PARTS.map((id) => ({
    id,
    label: t(`api.shell.collection.part.${id}`),
    mark: id === "variables" ? form.variables.length || null : null,
    dot: (id === "auth" && form.auth.kind !== "none") || (id === "scripts" && !!(form.scripts.preRequest.trim() || form.scripts.test.trim())) || (id === "connection" && !!(form.proxy || form.caCerts || form.clientCerts.length)),
  })),
);
const groups = groupOptions(() => "api");
const envs = envOptions();
const hosts = hostOptions();
const hostList = computed(() => [{ value: "", label: t("api.shell.collection.direct") }, ...hosts.value]);
const variables = computed(() => (form.id ? api.variablesFor(form.id, null) : []));
const badProxy = computed(() => form.proxy.trim() !== "" && !/^(https?|socks5h?):\/\/\S+$/i.test(form.proxy.trim()) && !form.proxy.includes("{{"));
async function distrust(address: string) {
  try {
    await apiCertificateTrust(form.id, address, null);
    await api.loadLocal(form.id);
  } catch (e) {
    failApi(e);
  }
}
const save = () =>
  form.name.trim() &&
  !badProxy.value &&
  submit(async () => {
    const list = tidyVariables(form.variables);
    const saved = await api.saveCollection({ ...form, name: form.name.trim(), proxy: form.proxy.trim(), variables: list });
    for (const c of localChanges(savedLocal, local.value, list)) await api.setLocalValue(saved.id, "collection", c.key, c.value, c.secret);
    emit("close");
    // After the dialog gives the focus back, so that the pane does not lose it.
    if (!props.value.id) setTimeout(() => openApi(saved.id), 0);
  });
const close = async () => (state() === before || (await ui.confirm({ title: t("api.shell.discardTitle"), confirmLabel: t("api.shell.discard"), danger: true }))) && emit("close");
</script>
<template>
  <UiDialog :title="t(value.id ? 'api.shell.collection.edit' : 'api.shell.collection.new')" :width="800" @close="close">
    <form id="api-collection" class="flex h-[480px] max-h-[62vh] flex-col gap-3" @submit.prevent="save">
      <SegmentedTabs v-model="part" :items="tabs" :label="t('api.shell.collection.edit')" />
      <div class="min-h-0 flex-1 overflow-y-auto">
        <div v-if="part === 'general'" class="grid grid-cols-2 gap-x-4 gap-y-3 pb-1">
          <UiField v-slot="{ id }" class="col-span-2" :label="t('common.name')"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" /></UiField>
          <UiField v-slot="{ id }" :label="t('host.group')"><UiSelect :id="id" :model-value="form.groupId ?? ''" :options="groups" @update:model-value="form.groupId = $event || null" /></UiField>
          <UiField :label="t('common.color')"><UiColor v-model="form.color" :label="t('common.color')" /></UiField>
          <UiField v-slot="{ id }" :label="t('api.shell.collection.host')" :hint="t('api.shell.collection.hostHint')"><UiSelect :id="id" :model-value="form.hostId ?? ''" :options="hostList" @update:model-value="form.hostId = $event || null" /></UiField>
          <UiField v-slot="{ id }" :label="t('api.shell.environment.mark')" :hint="t('api.shell.collection.markHint')"><UiSelect :id="id" :model-value="form.environment" :options="envs" @update:model-value="form.environment = $event as Environment" /></UiField>
          <UiField v-slot="{ id }" class="col-span-2" :label="t('api.shell.collection.description')" optional><textarea :id="id" v-model="form.description" rows="6" class="field" /></UiField>
          <p v-if="form.link" class="col-span-2 text-xs text-muted">{{ t("api.shell.link.pointGit") }} <span class="selectable font-mono">{{ form.link.path }}</span></p>
        </div>
        <template v-else-if="part === 'variables'">
          <VariableTable v-model="form.variables" v-model:local="local" :label="t('api.shell.variables.title')" />
          <p class="mt-2 max-w-[62ch] text-xs text-faint">{{ t("api.shell.variables.localHint") }}</p>
        </template>
        <AuthEditor v-else-if="part === 'auth'" v-model="form.auth" root :variables="variables" />
        <div v-else-if="part === 'scripts'" class="h-full rounded-md border border-line"><ScriptsEditor level="collection" v-model="form.scripts" :variables="variables" /></div>
        <div v-else class="flex flex-col gap-5 pb-1">
          <UiField v-slot="{ id, invalid, describedby }" :label="t('api.shell.collection.proxy')" optional :hint="t('api.shell.collection.proxyHint')" :error="badProxy ? t('api.shell.collection.proxyInvalid') : null"><input :id="id" v-model="form.proxy" type="text" class="field font-mono" spellcheck="false" placeholder="http://proxy.example.com:3128" :aria-invalid="invalid" :aria-describedby="describedby" /></UiField>
          <UiField v-slot="{ id, describedby }" :label="t('api.shell.collection.caCerts')" optional :hint="t('api.shell.collection.caCertsHint')"><textarea :id="id" v-model="form.caCerts" rows="4" class="field font-mono text-xs" spellcheck="false" placeholder="-----BEGIN CERTIFICATE-----" :aria-describedby="describedby" /></UiField>
          <ClientCertificates v-model="form.clientCerts" />
          <section v-if="form.id">
            <h3 class="mb-1 text-xs font-medium text-muted">{{ t("api.shell.collection.trusted") }}</h3>
            <ul v-if="trusted.length" class="rounded-md border border-line">
              <li v-for="[address, fingerprint] in trusted" :key="address" class="flex items-center gap-2 border-b border-line px-3 py-1.5 last:border-0">
                <div class="selectable min-w-0 flex-1 font-mono text-xs"><p>{{ address }}</p><p class="truncate text-faint" :title="fingerprint">{{ fingerprint }}</p></div>
                <IconButton :icon="Trash2" :size="14" :label="t('api.shell.collection.distrust', { address })" @click="distrust(address)" />
              </li>
            </ul>
            <p v-else class="text-xs text-faint">{{ t("api.shell.collection.trustedNone") }}</p>
          </section>
        </div>
      </div>
      <ApiError v-if="error" :error="error" />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="close">{{ t("common.cancel") }}</button>
      <button type="submit" form="api-collection" class="btn btn-primary" :disabled="busy || !form.name.trim() || badProxy">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
