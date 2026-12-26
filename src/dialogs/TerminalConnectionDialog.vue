<script setup lang="ts">
import { computed, onMounted, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiColor from "@/components/ui/UiColor.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiPick from "@/components/ui/UiPick.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiTags from "@/components/ui/UiTags.vue";
import UiWarning from "@/components/ui/UiWarning.vue";
import type { Environment } from "@/ipc/bindings/Environment";
import type { SerialFlow } from "@/ipc/bindings/SerialFlow";
import type { SerialParity } from "@/ipc/bindings/SerialParity";
import type { SerialPort } from "@/ipc/bindings/SerialPort";
import type { TerminalConnection } from "@/ipc/bindings/TerminalConnection";
import type { TerminalConnectionKind } from "@/ipc/bindings/TerminalConnectionKind";
import { isAndroid } from "@/lib/platform";
import { serialPortGet, serialPorts } from "@/ipc/commands";
import { envOptions, groupOptions, hostOptions } from "@/lib/options";
import { connectionErrors } from "@/lib/remote";
import { portOptions, saveConnection } from "@/lib/remote-save";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";

const props = defineProps<{ value: TerminalConnection; onSaved?: () => void }>();
const emit = defineEmits<{ close: [] }>();
const entities = useEntities();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const form = reactive<TerminalConnection>({ ...props.value, tags: [...props.value.tags] });
const touched = ref(false);
const serial = computed(() => form.kind === "serial");

const BAUD = [1200, 2400, 4800, 9600, 19_200, 38_400, 57_600, 115_200, 230_400, 460_800, 921_600];
/** As text, so that what is typed wrong stays there to be fixed. */
const baud = ref(String(form.baudRate));
watch(baud, (text) => (form.baudRate = Number(text)));
const numbers = (list: number[]) => list.map((n) => ({ value: String(n), label: String(n) }));
const kinds = computed(() => (["telnet", "serial"] as const).filter((v) => v !== "serial" || !isAndroid || form.kind === v).map((value) => ({ value, label: t(`remote.connection.kind.${value}`) })));
const parities = computed(() => (["none", "odd", "even"] as const).map((value) => ({ value, label: t(`remote.connection.parity.${value}`) })));
const flows = computed(() => (["none", "software", "hardware"] as const).map((value) => ({ value, label: t(`remote.connection.flow.${value}`) })));
const envs = envOptions();
const hosts = hostOptions();
const groups = groupOptions(() => "remote");
const tunnel = computed(() => [{ value: "", label: t("db.direct") }, ...hosts.value]);
const invalid = computed(() => connectionErrors(form));
const valid = computed(() => !Object.values(invalid.value).some(Boolean));

const port = ref("");
/** `null` while looking. Without the list, a name can still be typed. */
const found = ref<SerialPort[] | null>(null);
/** Not known yet: saving must not erase the port that was chosen before. */
let portKnown = !props.value.id;
const ports = computed(() => portOptions(found.value, port.value));
onMounted(async () => {
  const saved = props.value.id ? serialPortGet(props.value.id) : Promise.resolve(null);
  const [listed, chosen] = await Promise.allSettled([serialPorts(), saved]);
  found.value = listed.status === "fulfilled" ? listed.value : [];
  if (chosen.status === "fulfilled" && !portKnown) {
    port.value = chosen.value ?? "";
    portKnown = true;
  }
});
function setPort(value: string) {
  port.value = value;
  portKnown = true;
}
const save = () => {
  touched.value = true;
  if (!valid.value) return;
  void submit(async () => {
    await saveConnection(form, portKnown ? port.value : undefined);
    emit("close");
    props.onSaved?.();
  });
};
</script>
<template>
  <UiDialog :title="t(value.id ? 'remote.connection.edit' : 'remote.newConnection')" :width="620" @close="$emit('close')">
    <form id="connection-form" class="flex flex-col gap-4" novalidate @submit.prevent="save">
      <div class="grid grid-cols-[1fr_1fr_90px] gap-x-4 gap-y-3">
        <UiField v-slot="{ id }" :label="t('remote.connection.kindLabel')"><UiSelect :id="id" :model-value="form.kind" :options="kinds" @update:model-value="form.kind = $event as TerminalConnectionKind" /></UiField>
        <UiField v-slot="{ id, invalid: bad }" class="col-span-2" :label="t('common.name')" :error="touched && invalid.name ? t('form.required') : null"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" :aria-invalid="bad" /></UiField>
        <template v-if="serial">
          <UiField v-slot="{ id, describedby }" class="col-span-3" :label="t('remote.connection.port')" :hint="t('remote.connection.portHint')"><UiPick :id="id" :model-value="port" :options="ports" :describedby="describedby" @update:model-value="setPort" /></UiField>
          <div class="col-span-3 grid grid-cols-3 gap-x-4 gap-y-3">
            <UiField v-slot="{ id, invalid: bad }" :label="t('remote.connection.baudRate')" :error="touched && invalid.baudRate ? t('remote.connection.baudInvalid') : null"><UiPick :id="id" v-model="baud" :options="numbers(BAUD)" :invalid="bad" /></UiField>
            <UiField v-slot="{ id }" :label="t('remote.connection.dataBits')"><UiSelect :id="id" :model-value="String(form.dataBits)" :options="numbers([5, 6, 7, 8])" @update:model-value="form.dataBits = Number($event)" /></UiField>
            <UiField v-slot="{ id }" :label="t('remote.connection.stopBits')"><UiSelect :id="id" :model-value="String(form.stopBits)" :options="numbers([1, 2])" @update:model-value="form.stopBits = Number($event)" /></UiField>
            <UiField v-slot="{ id }" :label="t('remote.connection.parityLabel')"><UiSelect :id="id" :model-value="form.parity" :options="parities" @update:model-value="form.parity = $event as SerialParity" /></UiField>
            <UiField v-slot="{ id }" class="col-span-2" :label="t('remote.connection.flowLabel')"><UiSelect :id="id" :model-value="form.flow" :options="flows" @update:model-value="form.flow = $event as SerialFlow" /></UiField>
          </div>
        </template>
        <template v-else>
          <UiField v-slot="{ id }" class="col-span-3" :label="t('remote.via')"><UiSelect :id="id" :model-value="form.hostId ?? ''" :options="tunnel" @update:model-value="form.hostId = $event || null" /></UiField>
          <UiField v-slot="{ id, invalid: bad, describedby }" class="col-span-2" :label="t('remote.address')" :error="touched && invalid.address ? t('form.addressInvalid') : null" :hint="form.hostId ? t('remote.addressTunnel') : undefined"><input :id="id" v-model="form.address" type="text" class="field font-mono" autocomplete="off" spellcheck="false" :aria-invalid="bad" :aria-describedby="describedby" /></UiField>
          <UiField v-slot="{ id, invalid: bad }" :label="t('host.port')" :error="touched && invalid.port ? t('form.portInvalid') : null"><input :id="id" v-model.number="form.port" type="number" min="1" max="65535" class="field font-mono" :aria-invalid="bad" /></UiField>
          <UiWarning v-if="!form.hostId" class="col-span-3" :title="t('remote.connection.plainTelnet')" :body="t('remote.connection.plainTelnetBody')" />
        </template>
        <UiField v-slot="{ id }" class="col-span-3" :label="t('host.group')"><UiSelect :id="id" :model-value="form.groupId ?? ''" :options="groups" @update:model-value="form.groupId = $event || null" /></UiField>
        <UiField v-slot="{ id }" :label="t('env.label')"><UiSelect :id="id" :model-value="form.environment" :options="envs" @update:model-value="form.environment = $event as Environment" /></UiField>
        <UiField class="col-span-2" :label="t('common.color')"><UiColor v-model="form.color" :label="t('common.color')" /></UiField>
        <UiField v-slot="{ id }" class="col-span-3" :label="t('common.tags')" optional><UiTags :id="id" v-model="form.tags" :suggestions="entities.allTags" /></UiField>
      </div>
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="$emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="connection-form" class="btn btn-primary" :disabled="busy">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
