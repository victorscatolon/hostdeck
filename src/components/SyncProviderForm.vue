<script setup lang="ts">
import { open } from "@/lib/dialog";
import { computed, onMounted, reactive, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiCheck from "./ui/UiCheck.vue";
import UiDialog from "./ui/UiDialog.vue";
import UiError from "./ui/UiError.vue";
import UiField from "./ui/UiField.vue";
import UiSelect from "./ui/UiSelect.vue";
import UiSpinner from "./ui/UiSpinner.vue";
import type { OAuthService } from "@/ipc/bindings/OAuthService";
import type { SyncProviderConfig } from "@/ipc/bindings/SyncProviderConfig";
import { syncConfigure, syncJoin, syncOauth, syncOauthConfigured } from "@/ipc/commands";
import { isAndroid } from "@/lib/platform";
import { hostOptions } from "@/lib/options";
import { useSubmit } from "@/lib/use-form";
import { useSync } from "@/stores/sync";
const props = defineProps<{ join: boolean; switching: boolean }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const KINDS = ["folder", "s3", "webDav", "sftp", "googleDrive", "dropbox", "oneDrive"] as const;
type Kind = (typeof KINDS)[number];
const isOauth = (k: Kind): k is OAuthService => k === "googleDrive" || k === "dropbox" || k === "oneDrive";
const kind = ref<Kind>(isAndroid ? "googleDrive" : "folder");
const form = reactive({ path: "", endpoint: "", region: "auto", bucket: "", prefix: "portopus", accessKeyId: "", secretAccessKey: "", username: "", password: "", root: "/portopus", hostId: "" });
const migrate = ref(true);
const master = ref("");
const oauthReady = ref<OAuthService[]>([]);
/** Services already authorized in this window. */
const connected = ref(new Set<OAuthService>());
onMounted(async () => (oauthReady.value = await syncOauthConfigured().catch(() => [])));
const kinds = computed(() => KINDS.filter((k) => k !== "folder" || !isAndroid).map((k) => ({ value: k, label: t(`sync.provider.${k}`) })));
const hosts = hostOptions();
const missingClient = computed(() => isOauth(kind.value) && !oauthReady.value.includes(kind.value));
const insecure = computed(() => /^http:\/\/(?!localhost|127\.|\[::1\])/i.test(form.endpoint.trim()));
const config = computed<SyncProviderConfig | null>(() => {
  const f = form;
  const k = kind.value;
  if (isOauth(k)) return connected.value.has(k) ? { type: "oAuth", service: k, root: f.root } : null;
  if (k === "folder") return f.path ? { type: "folder", path: f.path } : null;
  if (k === "sftp") return f.hostId && f.root ? { type: "sftp", hostId: f.hostId, root: f.root } : null;
  if (k === "webDav") return f.endpoint && f.username ? { type: "webDav", endpoint: f.endpoint.trim(), username: f.username, password: f.password, root: f.root } : null;
  return f.bucket && f.accessKeyId && f.secretAccessKey ? { type: "s3", endpoint: f.endpoint.trim() || null, region: f.region.trim() || "auto", bucket: f.bucket.trim(), prefix: f.prefix.trim(), accessKeyId: f.accessKeyId.trim(), secretAccessKey: f.secretAccessKey } : null;
});
async function pick() {
  const path = await open({ directory: true });
  if (path) form.path = path;
}
const authorize = () => submit(async () => {
  const service = kind.value;
  if (!isOauth(service)) return;
  await syncOauth(service);
  connected.value = new Set([...connected.value, service]);
});
const save = () => {
  const c = config.value;
  if (!c || (props.join && !master.value)) return;
  void submit(async () => {
    if (props.join) await syncJoin(c, master.value);
    else await syncConfigure(c, props.switching && migrate.value);
    form.secretAccessKey = form.password = master.value = "";
    await useSync().load();
    emit("close");
  });
};
</script>
<template>
  <UiDialog :title="t(join ? 'sync.joinTitle' : switching ? 'sync.switchTitle' : 'sync.setupTitle')" :description="t(join ? 'sync.joinBody' : 'sync.setupBody')" :width="540" @close="emit('close')">
    <form id="sync-form" class="grid grid-cols-2 gap-x-4 gap-y-3" @submit.prevent="save">
      <UiField v-slot="{ id }" class="col-span-2" :label="t('sync.providerLabel')"><UiSelect :id="id" :model-value="kind" :options="kinds" @update:model-value="kind = $event as Kind" /></UiField>
      <UiField v-if="kind === 'folder'" v-slot="{ id }" class="col-span-2" :label="t('sync.folder')" :hint="t('sync.folderHint')"><div class="flex gap-2"><input :id="id" v-model="form.path" type="text" class="field font-mono text-xs" spellcheck="false" /><button type="button" class="btn" @click="pick">{{ t("common.browse") }}</button></div></UiField>
      <template v-if="kind === 's3'">
        <UiField v-slot="{ id }" class="col-span-2" :label="t('sync.endpoint')" optional :hint="t('sync.endpointHint')" :error="insecure ? t('sync.insecure') : null"><input :id="id" v-model="form.endpoint" type="text" class="field font-mono text-xs" spellcheck="false" placeholder="https://" /></UiField>
        <UiField v-slot="{ id }" :label="t('sync.bucket')"><input :id="id" v-model="form.bucket" type="text" class="field font-mono text-xs" spellcheck="false" /></UiField>
        <UiField v-slot="{ id }" :label="t('sync.region')"><input :id="id" v-model="form.region" type="text" class="field font-mono text-xs" spellcheck="false" /></UiField>
        <UiField v-slot="{ id }" :label="t('sync.accessKey')"><input :id="id" v-model="form.accessKeyId" type="text" class="field font-mono text-xs" autocomplete="off" spellcheck="false" /></UiField>
        <UiField v-slot="{ id }" :label="t('sync.secretKey')"><input :id="id" v-model="form.secretAccessKey" type="password" class="field font-mono text-xs" autocomplete="new-password" /></UiField>
        <UiField v-slot="{ id }" class="col-span-2" :label="t('sync.prefix')"><input :id="id" v-model="form.prefix" type="text" class="field font-mono text-xs" spellcheck="false" /></UiField>
      </template>
      <template v-if="kind === 'webDav'">
        <UiField v-slot="{ id }" class="col-span-2" :label="t('sync.webdavUrl')" :error="insecure ? t('sync.insecure') : null" :hint="t('sync.webdavHint')"><input :id="id" v-model="form.endpoint" type="text" class="field font-mono text-xs" spellcheck="false" placeholder="https://" /></UiField>
        <UiField v-slot="{ id }" :label="t('host.username')"><input :id="id" v-model="form.username" type="text" class="field font-mono text-xs" autocomplete="off" spellcheck="false" /></UiField>
        <UiField v-slot="{ id }" :label="t('auth.password')"><input :id="id" v-model="form.password" type="password" class="field font-mono text-xs" autocomplete="new-password" /></UiField>
      </template>
      <UiField v-if="kind === 'sftp'" v-slot="{ id }" class="col-span-2" :label="t('tunnel.host')"><UiSelect :id="id" v-model="form.hostId" :options="hosts" :placeholder="t('tunnel.pickHost')" /></UiField>
      <template v-if="isOauth(kind)">
        <p v-if="missingClient" class="col-span-2 rounded-md bg-panel px-3 py-2 text-muted">{{ t("sync.noClient", { name: t(`sync.provider.${kind}`) }) }}</p>
        <div v-else class="col-span-2 flex items-center gap-3"><button type="button" class="btn" :disabled="busy" @click="authorize"><UiSpinner v-if="busy && !config" />{{ t("sync.authorize", { name: t(`sync.provider.${kind}`) }) }}</button><span v-if="connected.has(kind)" class="text-accent" role="status">{{ t("sync.authorized") }}</span><span v-else class="text-xs text-muted">{{ t("sync.authorizeHint") }}</span></div>
      </template>
      <UiField v-if="kind !== 'folder' && kind !== 's3'" v-slot="{ id }" class="col-span-2" :label="t('sync.root')"><input :id="id" v-model="form.root" type="text" class="field font-mono text-xs" spellcheck="false" /></UiField>
      <UiField v-if="join" v-slot="{ id }" class="col-span-2 border-t border-line pt-3" :label="t('sync.joinPassword')" :hint="t('sync.joinPasswordHint')"><input :id="id" v-model="master" type="password" class="field" autocomplete="current-password" /></UiField>
      <UiCheck v-if="switching && !join" v-model="migrate" class="col-span-2" :label="t('sync.migrate')" />
      <UiError v-if="error" class="col-span-2" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="sync-form" class="btn btn-primary" :disabled="busy || !config || (join && !master)"><UiSpinner v-if="busy" />{{ t(join ? "sync.join" : "sync.enable") }}</button>
    </template>
  </UiDialog>
</template>
