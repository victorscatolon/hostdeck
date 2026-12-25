<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { computed, nextTick, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import BrandIcon from "@/components/BrandIcon.vue";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import SecretInput from "@/components/SecretInput.vue";
import UiColor from "@/components/ui/UiColor.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import UiSwitch from "@/components/ui/UiSwitch.vue";
import UiTags from "@/components/ui/UiTags.vue";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import type { Environment } from "@/ipc/bindings/Environment";
import type { TlsMode } from "@/ipc/bindings/TlsMode";
import { dbTest } from "@/ipc/commands";
import { DEFAULT_PORT, newDb } from "@/lib/defaults";
import { DRIVERS, ENGINES, isMongoUri, mongoServer, splitCredentials } from "@/lib/engines";
import { envOptions, groupOptions, hostOptions } from "@/lib/options";
import { saveWithSecrets, secretDraft } from "@/lib/secrets";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";

const props = defineProps<{ value: DbConnection }>();
const emit = defineEmits<{ close: [] }>();
const entities = useEntities();
const { t } = useI18n();
const saving = useSubmit();
const testing = useSubmit();
const form = reactive<DbConnection>({ ...props.value, tags: [...props.value.tags] });
const password = ref(secretDraft(props.value.passwordSecretId));
const touched = ref(false);
const tested = ref<string | null>(null);
const sqlite = computed(() => form.driver === "sqlite");

const drivers = DRIVERS.map((v) => ({ value: v, label: t(`db.driver.${v}`) }));
const engine = computed(() => ENGINES[form.driver]);
const tls = computed(() => engine.value.tls.map((v) => ({ value: v, label: t(`db.tls.${v}`) })));
const envs = envOptions();
const hosts = hostOptions();
const groups = groupOptions(() => "database");
const tunnel = computed(() => [{ value: "", label: t("db.direct") }, ...hosts.value]);
watch(() => form.driver, (now, before) => {
  if (form.port === DEFAULT_PORT[before] || !form.port) form.port = DEFAULT_PORT[now];
  // A mode chosen by hand stays, as long as the other database has it.
  if (form.tls === ENGINES[before].defaultTls || !ENGINES[now].tls.includes(form.tls)) form.tls = ENGINES[now].defaultTls;
});
/** MongoDB: the whole connection string, or its parts. A string cannot go through a tunnel. */
const mongoBy = ref<"uri" | "server">(props.value.address.includes("://") || (!props.value.id && props.value.address === newDb().address) ? "uri" : "server");
const mongoWays = computed(() => (["uri", "server"] as const).map((id) => ({ id, label: t(`db.mongo.${id}`) })));
const byUri = computed(() => form.driver === "mongodb" && !form.hostId && mongoBy.value === "uri");
const uri = ref(props.value.address.includes("://") ? props.value.address : "");
/** The other way starts from what was typed in this one. */
watch(byUri, (now) => {
  if (form.driver !== "mongodb") return;
  if (now) {
    const { address, port } = form;
    if (address.includes("://")) uri.value = address;
    else if (address.trim() && address !== newDb().address) uri.value = `mongodb://${address.includes(":") ? `[${address}]` : address}:${port}`;
    return;
  }
  const server = mongoServer(uri.value);
  if (server) Object.assign(form, { address: server.address, port: server.port, database: form.database || server.database || null });
});
/** A pasted MongoDB address brings the login: the password goes to the vault. */
function tidyAddress() {
  if (form.driver !== "mongodb") return;
  if (!byUri.value && !form.hostId && form.address.includes("://")) {
    uri.value = form.address;
    form.address = newDb().address;
    mongoBy.value = "uri";
  }
  const from = byUri.value ? uri.value : form.address;
  const found = splitCredentials(from);
  if (found?.username) form.username = found.username;
  if (found?.password) password.value = { ...password.value, value: found.password };
  if (byUri.value) uri.value = (found?.address ?? from).trim();
  else if (found) form.address = found.address;
}
const pasted = () => void nextTick(tidyAddress);
const databaseLabel = computed(() => (form.driver === "oracle" ? t("db.service") : form.driver === "redis" ? t("db.number") : t("db.database")));
watch([form, password, uri], () => (tested.value = null), { deep: true });

const invalid = computed(() => ({
  name: !form.name.trim(),
  file: sqlite.value && !form.filePath?.trim(),
  address: byUri.value ? !isMongoUri(uri.value) : !sqlite.value && !form.address.trim(),
  port: !sqlite.value && !byUri.value && (!Number.isInteger(form.port) || form.port < 1 || form.port > 65535),
  username: !sqlite.value && !engine.value.anonymous && !form.username.trim(),
  database: form.driver === "oracle" ? !form.database?.trim() : form.driver === "redis" && !/^\d*$/.test(form.database?.trim() ?? ""),
}));
const valid = computed(() => !Object.values(invalid.value).some(Boolean));
const text = (e: Event) => (e.target as HTMLInputElement).value;
const clean = (): DbConnection => ({
  ...form,
  name: form.name.trim(),
  address: (byUri.value ? uri.value : form.address).trim(),
  username: form.username.trim(),
  database: form.database?.trim() || null,
  caCertPath: form.caCertPath?.trim() || null,
  // SQLite is a local file: tunnel and TLS do not apply.
  ...(sqlite.value ? { hostId: null, tls: "disabled" as const } : { filePath: null }),
});
async function pick(field: "filePath" | "caCertPath") {
  const path = await open({ multiple: false });
  if (path) form[field] = path;
}
const test = () => {
  touched.value = true;
  tidyAddress();
  if (!valid.value) return;
  void testing.submit(async () => {
    tested.value = null;
    const removed = password.value.removed ? { passwordSecretId: null } : {};
    tested.value = await dbTest({ ...clean(), ...removed }, password.value.value || null);
  });
};
const save = () => {
  touched.value = true;
  tidyAddress();
  if (!valid.value) return;
  void saving.submit(async () => {
    await saveWithSecrets([password.value], ([passwordSecretId]) => entities.save("dbConnection", { ...clean(), passwordSecretId }));
    emit("close");
  });
};
</script>
<template>
  <UiDialog :title="t(value.id ? 'db.edit' : 'db.new')" :width="620" @close="$emit('close')">
    <form id="db-form" class="flex flex-col gap-4" novalidate @submit.prevent="save">
      <div class="grid grid-cols-[1fr_1fr_90px] gap-x-4 gap-y-3">
        <UiField v-slot="{ id }" :label="t('db.driverLabel')"><UiSelect :id="id" :model-value="form.driver" :options="drivers" @update:model-value="form.driver = $event as DbDriver"><template #icon="{ value: v }"><BrandIcon :driver="v as DbDriver" :size="18" /></template></UiSelect></UiField>
        <UiField v-slot="{ id, invalid: bad }" class="col-span-2" :label="t('common.name')" :error="touched && invalid.name ? t('form.required') : null"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" :aria-invalid="bad" /></UiField>
        <template v-if="sqlite">
          <UiField v-slot="{ id, invalid: bad }" class="col-span-3" :label="t('db.file')" :error="touched && invalid.file ? t('form.required') : null">
            <div class="flex gap-2">
              <input :id="id" :value="form.filePath ?? ''" type="text" class="field font-mono text-xs" spellcheck="false" :aria-invalid="bad" @input="form.filePath = text($event)" />
              <button type="button" class="btn" @click="pick('filePath')">{{ t("common.browse") }}</button>
            </div>
          </UiField>
        </template>
        <template v-else>
          <UiField v-slot="{ id }" class="col-span-3" :label="t('db.connectBy')" :hint="form.hostId ? t('db.tunnelHint') : undefined"><UiSelect :id="id" :model-value="form.hostId ?? ''" :options="tunnel" @update:model-value="form.hostId = $event || null" /></UiField>
          <div v-if="form.driver === 'mongodb' && !form.hostId" class="col-span-3 -mb-1"><SegmentedTabs v-model="mongoBy" :items="mongoWays" :label="t('db.mongo.by')" /></div>
          <UiField v-if="byUri" v-slot="{ id, invalid: bad }" class="col-span-3" :label="t('db.mongo.uri')" :error="touched && invalid.address ? t('db.mongo.invalid') : null" :hint="t('db.mongo.hint')"><input :id="id" v-model="uri" type="text" class="field font-mono text-xs" autocomplete="off" spellcheck="false" placeholder="mongodb+srv://user:password@cluster.example.net/shop" :aria-invalid="bad" @paste="pasted" @blur="tidyAddress" /></UiField>
          <UiField v-if="!byUri" v-slot="{ id, invalid: bad }" class="col-span-2" :label="t('host.address')" :error="touched && invalid.address ? t('form.required') : null"><input :id="id" v-model="form.address" type="text" class="field font-mono" spellcheck="false" :aria-invalid="bad" @blur="tidyAddress" /></UiField>
          <UiField v-if="!byUri" v-slot="{ id, invalid: bad }" :label="t('host.port')" :error="touched && invalid.port ? t('form.portInvalid') : null"><input :id="id" v-model.number="form.port" type="number" min="1" max="65535" class="field font-mono" :aria-invalid="bad" /></UiField>
          <UiField v-slot="{ id, invalid: bad }" :label="t('host.username')" :optional="engine.anonymous" :error="touched && invalid.username ? t('form.required') : null"><input :id="id" v-model="form.username" type="text" class="field font-mono" autocomplete="off" spellcheck="false" :aria-invalid="bad" /></UiField>
          <UiField v-slot="{ id }" class="col-span-2" :label="t('auth.password')" optional><SecretInput :id="id" v-model="password" /></UiField>
          <UiField v-slot="{ id, invalid: bad }" :label="databaseLabel" :optional="form.driver !== 'oracle'" :error="touched && invalid.database ? t(form.driver === 'redis' ? 'db.numberInvalid' : 'form.required') : null"><input :id="id" :value="form.database ?? ''" type="text" class="field font-mono" spellcheck="false" :aria-invalid="bad" @input="form.database = text($event)" /></UiField>
          <UiField v-slot="{ id }" class="col-span-2" :label="t('db.tlsLabel')" :hint="byUri ? t('db.mongo.tlsHint') : undefined"><UiSelect :id="id" :model-value="form.tls" :options="tls" @update:model-value="form.tls = $event as TlsMode" /></UiField>
          <UiField v-if="form.tls === 'verifyCa' || form.tls === 'verifyFull'" v-slot="{ id }" class="col-span-3" :label="t('db.caCert')" optional :hint="t('db.caCertHint')">
            <div class="flex gap-2">
              <input :id="id" :value="form.caCertPath ?? ''" type="text" class="field font-mono text-xs" spellcheck="false" @input="form.caCertPath = text($event)" />
              <button type="button" class="btn" @click="pick('caCertPath')">{{ t("common.browse") }}</button>
            </div>
          </UiField>
        </template>
        <UiField v-slot="{ id }" class="col-span-3" :label="t('host.group')"><UiSelect :id="id" :model-value="form.groupId ?? ''" :options="groups" @update:model-value="form.groupId = $event || null" /></UiField>
        <UiField v-slot="{ id }" :label="t('env.label')"><UiSelect :id="id" :model-value="form.environment" :options="envs" @update:model-value="form.environment = $event as Environment" /></UiField>
        <UiField class="col-span-2" :label="t('common.color')"><UiColor v-model="form.color" :label="t('common.color')" /></UiField>
        <UiField v-slot="{ id }" class="col-span-3" :label="t('common.tags')" optional><UiTags :id="id" v-model="form.tags" :suggestions="entities.allTags" /></UiField>
      </div>
      <UiSwitch v-model="form.readOnly" class="border-t border-line pt-4" :label="t('db.readOnly')" :hint="t('db.readOnlyHint')" />
      <p v-if="tested !== null" role="status" class="rounded-md bg-accent-soft px-3 py-2">{{ t("db.testOk") }}<span v-if="tested" class="font-mono text-xs"> {{ tested }}</span></p>
      <UiError v-if="saving.error.value ?? testing.error.value" :error="(saving.error.value ?? testing.error.value)!" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" :disabled="testing.busy.value" @click="test"><UiSpinner v-if="testing.busy.value" />{{ t("db.test") }}</button>
      <span class="flex-1" />
      <button type="button" class="btn" @click="$emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="db-form" class="btn btn-primary" :disabled="saving.busy.value">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
