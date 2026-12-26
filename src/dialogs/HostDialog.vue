<script setup lang="ts">
import { ArrowDown, ArrowUp, X } from "@lucide/vue";
import { computed, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import AuthEditor, { authDraft, saveAuth } from "@/components/AuthEditor.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiColor from "@/components/ui/UiColor.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSwitch from "@/components/ui/UiSwitch.vue";
import UiTags from "@/components/ui/UiTags.vue";
import UiWarning from "@/components/ui/UiWarning.vue";
import type { Environment } from "@/ipc/bindings/Environment";
import type { Host } from "@/ipc/bindings/Host";
import type { HostProtocol } from "@/ipc/bindings/HostProtocol";
import { isAndroid } from "@/lib/platform";
import { x11Status } from "@/ipc/commands";
import { isMac, isWindows } from "@/lib/combo";
import { newAuth } from "@/lib/defaults";
import { HOST_PORT, isSsh } from "@/lib/host";
import { envOptions, groupOptions, hostOptions } from "@/lib/options";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";

const props = defineProps<{ value: Host }>();
const emit = defineEmits<{ close: [] }>();
const entities = useEntities();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();

const form = reactive<Host>({ ...props.value, tags: [...props.value.tags], jumpHostIds: [...props.value.jumpHostIds] });
const auth = ref(authDraft(props.value.auth));
const touched = ref(false);
const ssh = computed(() => isSsh(form));
const protocols = computed(() => (["ssh", "ftps", "ftpsImplicit", "ftp"] as const).map((value) => ({ value, label: t(`host.protocolName.${value}`) })));
function setProtocol(next: HostProtocol) {
  if (!form.port || form.port === HOST_PORT[form.protocol]) form.port = HOST_PORT[next];
  form.protocol = next;
}
const invalid = computed(() => ({
  name: !form.name.trim(),
  address: !form.address.trim() || /\s/.test(form.address.trim()),
  port: !Number.isInteger(form.port) || form.port < 1 || form.port > 65535,
  username: ssh.value && !form.identityId && !form.username.trim(),
}));
const valid = computed(() => !Object.values(invalid.value).some(Boolean));

const envs = envOptions();
const groups = groupOptions(() => "host");
const identities = computed(() => [{ value: "", label: t("host.ownAuth") }, ...entities.lists.identity.map((i) => ({ value: i.id, label: i.name }))]);
const jumps = hostOptions(() => [form.id, ...form.jumpHostIds]);
const text = (v: string | null) => v ?? "";

/** Without an X server here the programs fail on the host, with a message that explains little. */
const display = ref<"checking" | "ok" | "missing" | null>(null);
const system = isWindows ? "windows" : isMac ? "mac" : "linux";
watch(
  () => ssh.value && form.x11 && !isAndroid,
  async (on) => {
    display.value = on ? "checking" : null;
    if (!on) return;
    const found = await x11Status().then((s) => s.available, () => false);
    if (display.value === "checking") display.value = found ? "ok" : "missing";
  },
  { immediate: true },
);

/** Pasting "user@host:port" fills the three fields; "ftp://" switches the protocol. */
function splitAddress() {
  const url = /^(ssh|sftp|ftps?):\/\//i.exec(form.address.trim());
  const m = /^(?:([^@\s]+)@)?(\[[^\]]+\]|[^:/\s]+)(?::(\d+))?\/?$/.exec(form.address.trim().slice(url?.[0].length ?? 0));
  if (!m || (!url && !m[1] && !m[3])) return;
  if (url) {
    const scheme = url[1].toLowerCase();
    if (scheme === "ssh" || scheme === "sftp") setProtocol("ssh");
    else if (scheme === "ftp") setProtocol("ftp");
    else if (form.protocol !== "ftpsImplicit") setProtocol("ftps");
  }
  form.address = m[2].replace(/^\[|\]$/g, "");
  if (m[1]) form.username = m[1];
  if (m[3]) form.port = Number(m[3]);
  if (!form.name) form.name = form.address;
}
function moveJump(i: number, step: number) {
  form.jumpHostIds.splice(i + step, 0, ...form.jumpHostIds.splice(i, 1));
}
const save = () => {
  touched.value = true;
  splitAddress();
  if (!valid.value) return;
  void submit(async () => {
    const base = { ...form, name: form.name.trim(), address: form.address.trim(), username: form.username.trim(), startupCommand: form.startupCommand?.trim() || null };
    // Another server: the system is detected again on the next connection.
    if (base.address !== props.value.address || base.port !== props.value.port || base.protocol !== props.value.protocol) base.os = null;
    // What does not exist in FTP is not kept hidden.
    if (!ssh.value) Object.assign(base, { jumpHostIds: [], startupCommand: null, x11: false });
    // With an identity, the host's own authentication no longer applies and the old secrets are
    // deleted.
    const draft = form.identityId ? { ...auth.value, keySource: "none" as const, password: { ...auth.value.password, value: "", removed: true }, auth: newAuth() } : ssh.value ? auth.value : { ...auth.value, keySource: "none" as const, auth: { ...auth.value.auth, methods: ["password" as const] } };
    await saveAuth(draft, (a) => entities.save("host", { ...base, auth: a }));
    emit("close");
  });
};
</script>
<template>
  <UiDialog :title="t(value.id ? 'host.edit' : 'host.new')" :width="640" @close="$emit('close')">
    <form id="host-form" class="flex flex-col gap-5" novalidate @submit.prevent="save">
      <div class="grid grid-cols-[1fr_1fr_90px] gap-x-4 gap-y-3">
        <UiField v-slot="{ id }" class="col-span-3" :label="t('host.protocol')" :hint="t(`host.protocolHint.${form.protocol}`)"><UiSelect :id="id" :model-value="form.protocol" :options="protocols" @update:model-value="setProtocol($event as HostProtocol)" /></UiField>
        <UiField v-slot="{ id, invalid: bad }" class="col-span-2" :label="t('host.address')" :error="touched && invalid.address ? t('form.addressInvalid') : null" :hint="t('host.addressHint')">
          <input :id="id" v-model="form.address" type="text" class="field font-mono" spellcheck="false" autocomplete="off" :aria-invalid="bad" @blur="splitAddress" />
        </UiField>
        <UiField v-slot="{ id, invalid: bad }" :label="t('host.port')" :error="touched && invalid.port ? t('form.portInvalid') : null">
          <input :id="id" v-model.number="form.port" type="number" min="1" max="65535" class="field font-mono" :aria-invalid="bad" />
        </UiField>
        <UiField v-slot="{ id, invalid: bad }" :label="t('common.name')" :error="touched && invalid.name ? t('form.required') : null">
          <input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" :aria-invalid="bad" />
        </UiField>
        <UiField v-slot="{ id }" class="col-span-2" :label="t('host.group')"><UiSelect :id="id" :model-value="text(form.groupId)" :options="groups" @update:model-value="form.groupId = $event || null" /></UiField>
        <UiField v-slot="{ id }" :label="t('env.label')" :hint="form.environment === 'production' ? t('env.productionHint') : undefined"><UiSelect :id="id" :model-value="form.environment" :options="envs" @update:model-value="form.environment = $event as Environment" /></UiField>
        <UiField class="col-span-2" :label="t('common.color')"><UiColor v-model="form.color" :label="t('common.color')" /></UiField>
        <UiField v-slot="{ id }" class="col-span-3" :label="t('common.tags')" optional><UiTags :id="id" v-model="form.tags" :suggestions="entities.allTags" /></UiField>
      </div>

      <section class="border-t border-line pt-4">
        <h3 class="mb-3 font-semibold">{{ t("host.authSection") }}</h3>
        <div class="mb-3 grid grid-cols-2 gap-4">
          <UiField v-slot="{ id }" :label="t('host.identity')"><UiSelect :id="id" :model-value="text(form.identityId)" :options="identities" @update:model-value="form.identityId = $event || null" /></UiField>
          <UiField v-if="!form.identityId" v-slot="{ id, invalid: bad }" :label="t('host.username')" :hint="ssh ? undefined : t('host.anonymousHint')" :error="touched && invalid.username ? t('form.required') : null">
            <input :id="id" v-model="form.username" type="text" class="field font-mono" autocomplete="off" spellcheck="false" :aria-invalid="bad" />
          </UiField>
        </div>
        <AuthEditor v-if="!form.identityId" v-model="auth" :password-only="!ssh" />
      </section>

      <section class="border-t border-line pt-4">
        <h3 class="mb-3 font-semibold">{{ t("host.connectionSection") }}</h3>
        <div class="grid grid-cols-2 gap-x-4 gap-y-3">
          <template v-if="ssh">
          <UiField v-slot="{ id }" class="col-span-2" :label="t('host.jumps')" :hint="t('host.jumpsHint')">
            <ol v-if="form.jumpHostIds.length" class="mb-1.5 divide-y divide-line rounded-md border border-line">
              <li v-for="(j, i) in form.jumpHostIds" :key="j" class="flex h-[30px] items-center gap-2 px-2.5">
                <span class="tabular-nums text-faint">{{ i + 1 }}</span><span class="flex-1 truncate">{{ entities.hostById.get(j)?.name ?? t("host.missing") }}</span>
                <IconButton :icon="ArrowUp" :size="13" :label="t('auth.moveUp', { name: entities.hostById.get(j)?.name ?? '' })" :disabled="i === 0" @click="moveJump(i, -1)" />
                <IconButton :icon="ArrowDown" :size="13" :label="t('auth.moveDown', { name: entities.hostById.get(j)?.name ?? '' })" :disabled="i === form.jumpHostIds.length - 1" @click="moveJump(i, 1)" />
                <IconButton :icon="X" :size="13" :label="t('common.removeItem', { name: entities.hostById.get(j)?.name ?? '' })" @click="form.jumpHostIds.splice(i, 1)" />
              </li>
            </ol>
            <UiSelect :id="id" model-value="" :options="jumps" :placeholder="t('host.addJump')" :disabled="!jumps.length" @update:model-value="$event && form.jumpHostIds.push($event)" />
          </UiField>
          <UiField v-slot="{ id, describedby }" :label="t('host.keepalive')" :hint="t('host.keepaliveHint')"><input :id="id" v-model.number="form.keepaliveSecs" type="number" min="0" max="3600" class="field font-mono" :aria-describedby="describedby" /></UiField>
          <UiField v-slot="{ id }" :label="t('host.startup')" optional><input :id="id" :value="text(form.startupCommand)" type="text" class="field font-mono" spellcheck="false" @input="form.startupCommand = ($event.target as HTMLInputElement).value" /></UiField>
          <UiSwitch v-model="form.autoReconnect" class="col-span-2" :label="t('host.autoReconnect')" :hint="t('host.autoReconnectHint')" />
          <div class="col-span-2">
            <UiSwitch v-if="!isAndroid" v-model="form.x11" :label="t('remote.x11.label')" :hint="t('remote.x11.hint')" />
            <div v-if="display" role="status" class="mt-2">
              <UiWarning v-if="display === 'missing'" :title="t('remote.x11.missing')" :body="t(`remote.x11.install.${system}`)" />
              <p v-else class="text-xs text-muted">{{ t(`remote.x11.${display}`) }}</p>
              <p class="mt-1 text-xs text-faint">{{ t("remote.x11.applies") }}</p>
            </div>
          </div>
          </template>
          <UiField v-slot="{ id }" class="col-span-2" :label="t('host.notes')" optional><textarea :id="id" v-model="form.notes" rows="2" class="field" /></UiField>
        </div>
      </section>
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <p v-if="touched && !valid" class="flex-1 text-danger" role="alert">{{ t("form.fixErrors") }}</p>
      <button type="button" class="btn" @click="$emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="host-form" class="btn btn-primary" :disabled="busy">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
