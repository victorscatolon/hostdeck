<script setup lang="ts">
import { FileInput } from "@lucide/vue";
import { open } from "@tauri-apps/plugin-dialog";
import { computed, reactive, ref } from "vue";
import { useI18n } from "vue-i18n";
import SecretInput from "@/components/SecretInput.vue";
import UiColor from "@/components/ui/UiColor.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSwitch from "@/components/ui/UiSwitch.vue";
import UiTags from "@/components/ui/UiTags.vue";
import UiWarning from "@/components/ui/UiWarning.vue";
import type { DesktopProtocol } from "@/ipc/bindings/DesktopProtocol";
import type { Environment } from "@/ipc/bindings/Environment";
import type { RemoteDesktop } from "@/ipc/bindings/RemoteDesktop";
import { desktopReadRdp } from "@/ipc/commands";
import { DESKTOP_PORT } from "@/lib/defaults";
import { envOptions, groupOptions, hostOptions } from "@/lib/options";
import { baseName } from "@/lib/paths";
import { cleanDesktop, desktopErrors, mergeRdp } from "@/lib/remote";
import { saveWithSecrets, secretDraft } from "@/lib/secrets";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";

const props = defineProps<{ value: RemoteDesktop }>();
const emit = defineEmits<{ close: [] }>();
const entities = useEntities();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const form = reactive<RemoteDesktop>({ ...props.value, port: props.value.port || DESKTOP_PORT[props.value.protocol], tags: [...props.value.tags] });
const password = ref(secretDraft(props.value.passwordSecretId));
const touched = ref(false);
const imported = ref<string | null>(null);
const rdp = computed(() => form.protocol === "rdp");

const protocols = computed(() => (["rdp", "vnc"] as const).map((value) => ({ value, label: t(`remote.desktop.protocol.${value}`) })));
const envs = envOptions();
const hosts = hostOptions();
const groups = groupOptions(() => "remote");
const tunnel = computed(() => [{ value: "", label: t("db.direct") }, ...hosts.value]);
function setProtocol(next: DesktopProtocol) {
  if (!form.port || form.port === DESKTOP_PORT[form.protocol]) form.port = DESKTOP_PORT[next];
  form.protocol = next;
}
const invalid = computed(() => desktopErrors(form));
const valid = computed(() => !Object.values(invalid.value).some(Boolean));

const importRdp = () =>
  submit(async () => {
    const path = await open({ multiple: false, filters: [{ name: t("remote.desktop.rdpFile"), extensions: ["rdp"] }] });
    if (!path) return;
    Object.assign(form, mergeRdp(form, await desktopReadRdp(path)));
    imported.value = baseName(path);
  });
const save = () => {
  touched.value = true;
  if (!valid.value) return;
  void submit(async () => {
    await saveWithSecrets([password.value], ([passwordSecretId]) => entities.save("remoteDesktop", { ...cleanDesktop(form), passwordSecretId }));
    emit("close");
  });
};
</script>
<template>
  <UiDialog :title="t(value.id ? 'remote.desktop.edit' : 'remote.newDesktop')" :width="620" @close="$emit('close')">
    <form id="desktop-form" class="flex flex-col gap-4" novalidate @submit.prevent="save">
      <div class="grid grid-cols-[1fr_1fr_90px] gap-x-4 gap-y-3">
        <UiField v-slot="{ id }" :label="t('host.protocol')"><UiSelect :id="id" :model-value="form.protocol" :options="protocols" @update:model-value="setProtocol($event as DesktopProtocol)" /></UiField>
        <UiField v-slot="{ id, invalid: bad }" class="col-span-2" :label="t('common.name')" :error="touched && invalid.name ? t('form.required') : null"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" :aria-invalid="bad" /></UiField>
        <UiField v-slot="{ id }" class="col-span-3" :label="t('remote.via')"><UiSelect :id="id" :model-value="form.hostId ?? ''" :options="tunnel" @update:model-value="form.hostId = $event || null" /></UiField>
        <UiField v-slot="{ id, invalid: bad, describedby }" class="col-span-2" :label="t('remote.address')" :error="touched && invalid.address ? t('form.addressInvalid') : null" :hint="form.hostId ? t('remote.addressTunnel') : undefined"><input :id="id" v-model="form.address" type="text" class="field font-mono" autocomplete="off" spellcheck="false" :aria-invalid="bad" :aria-describedby="describedby" /></UiField>
        <UiField v-slot="{ id, invalid: bad }" :label="t('host.port')" :error="touched && invalid.port ? t('form.portInvalid') : null"><input :id="id" v-model.number="form.port" type="number" min="1" max="65535" class="field font-mono" :aria-invalid="bad" /></UiField>
        <UiWarning v-if="!rdp && !form.hostId" class="col-span-3" :title="t('remote.desktop.plainVnc')" :body="t('remote.desktop.plainVncBody')" />
        <UiField v-slot="{ id, invalid: bad, describedby }" :label="t('host.username')" :optional="!rdp" :error="touched && invalid.username ? t('form.required') : null" :hint="rdp ? undefined : t('remote.desktop.usernameHint')"><input :id="id" v-model="form.username" type="text" class="field font-mono" autocomplete="off" spellcheck="false" :aria-invalid="bad" :aria-describedby="describedby" /></UiField>
        <UiField v-if="rdp" v-slot="{ id }" class="col-span-2" :label="t('remote.desktop.domain')" optional><input :id="id" v-model="form.domain" type="text" class="field font-mono" autocomplete="off" spellcheck="false" /></UiField>
        <UiField v-slot="{ id, describedby }" :class="rdp ? 'col-span-3' : 'col-span-2'" :label="t('auth.password')" optional :hint="t('auth.passwordAsk')"><SecretInput :id="id" v-model="password" :describedby="describedby" /></UiField>
        <UiField v-slot="{ id }" class="col-span-3" :label="t('host.group')"><UiSelect :id="id" :model-value="form.groupId ?? ''" :options="groups" @update:model-value="form.groupId = $event || null" /></UiField>
        <UiField v-slot="{ id }" :label="t('env.label')"><UiSelect :id="id" :model-value="form.environment" :options="envs" @update:model-value="form.environment = $event as Environment" /></UiField>
        <UiField class="col-span-2" :label="t('common.color')"><UiColor v-model="form.color" :label="t('common.color')" /></UiField>
        <UiField v-slot="{ id }" class="col-span-3" :label="t('common.tags')" optional><UiTags :id="id" v-model="form.tags" :suggestions="entities.allTags" /></UiField>
      </div>
      <div class="flex flex-col gap-3 border-t border-line pt-4">
        <UiSwitch v-model="form.viewOnly" :label="t('remote.desktop.viewOnly')" :hint="t('remote.desktop.viewOnlyHint')" />
        <UiSwitch v-model="form.clipboard" :label="t('remote.desktop.clipboard')" :hint="t('remote.desktop.clipboardHint')" />
        <UiSwitch v-if="rdp" v-model="form.audio" :label="t('remote.desktop.audio')" :hint="t('remote.desktop.audioHint')" />
      </div>
      <p v-if="imported" role="status" class="rounded-md bg-accent-soft px-3 py-2">{{ t("remote.desktop.imported", { name: imported }) }}</p>
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <button v-if="!value.id" type="button" class="btn" :disabled="busy" @click="importRdp"><FileInput :size="14" aria-hidden="true" />{{ t("remote.desktop.importRdp") }}</button>
      <span class="flex-1" />
      <button type="button" class="btn" @click="$emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="desktop-form" class="btn btn-primary" :disabled="busy">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
