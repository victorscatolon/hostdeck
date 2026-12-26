<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSwitch from "@/components/ui/UiSwitch.vue";
import type { McpApproval } from "@/ipc/bindings/McpApproval";
import type { McpConfig } from "@/ipc/bindings/McpConfig";
import { useMcp } from "@/stores/mcp";
import { useUi } from "@/stores/ui";

const props = defineProps<{ config: McpConfig }>();
const { t } = useI18n();
const mcp = useMcp();
const ui = useUi();
const change = (patch: Partial<McpConfig>) => mcp.save({ ...(mcp.config ?? props.config), ...patch }).catch(ui.fail);
const approvals = computed(() => (["always", "production", "destructive"] as const).map((value) => ({ value, label: t(`agents.options.approvals.${value}`) })));

const port = ref(String(props.config.port));
watch(() => props.config.port, (p) => (port.value = String(p)));
const portError = computed(() => {
  const n = Number(port.value);
  return /^\d+$/.test(port.value.trim()) && n >= 1024 && n <= 65535 ? null : t("agents.options.portInvalid");
});
const savePort = () => !portError.value && Number(port.value) !== props.config.port && change({ port: Number(port.value) });

async function choose() {
  try {
    const folder = await open({ directory: true, defaultPath: props.config.localFolder ?? undefined });
    if (typeof folder === "string") await change({ localFolder: folder });
  } catch (e) {
    ui.fail(e);
  }
}
</script>
<template>
  <div class="flex max-w-[620px] flex-col gap-5">
    <UiField v-slot="{ id, describedby }" :label="t('agents.options.approval')" :hint="t('agents.options.approvalHint')">
      <UiSelect :id="id" :aria-describedby="describedby" :model-value="config.approval" :options="approvals" @update:model-value="change({ approval: $event as McpApproval })" />
    </UiField>
    <UiField v-slot="{ id, describedby }" :label="t('agents.options.folder')" :hint="t('agents.options.folderHint')">
      <div class="flex flex-wrap items-center gap-2">
        <input :id="id" class="field min-w-40 flex-1" :class="config.localFolder && 'font-mono'" readonly :value="config.localFolder ?? t('agents.options.folderNone')" :aria-describedby="describedby" />
        <button type="button" class="btn" @click="choose">{{ t("agents.options.choose") }}</button>
        <button v-if="config.localFolder" type="button" class="btn" @click="change({ localFolder: null })">{{ t("agents.options.clear") }}</button>
      </div>
    </UiField>
    <UiField v-slot="{ id, invalid, describedby }" :label="t('agents.options.port')" :hint="t('agents.options.portHint')" :error="portError">
      <input :id="id" v-model="port" class="field w-28! font-mono" inputmode="numeric" :aria-invalid="invalid" :aria-describedby="describedby" @change="savePort" />
    </UiField>
    <UiSwitch :model-value="config.autoStart" :label="t('agents.options.autoStart')" :hint="t('agents.options.autoStartHint')" @update:model-value="change({ autoStart: $event })" />
    <UiSwitch :model-value="config.keepUnlocked" :label="t('agents.options.keepUnlocked')" :hint="t('agents.options.keepUnlockedHint')" @update:model-value="change({ keepUnlocked: $event })" />
  </div>
</template>
