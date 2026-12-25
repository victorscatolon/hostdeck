<script setup lang="ts">
import { Copy, Eye, EyeOff } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import { containerEnv } from "@/ipc/commands";
import { copyText } from "@/lib/clipboard";
import { useEphemeral } from "@/lib/use-ephemeral";
import { useUi } from "@/stores/ui";
/** `shown` is false with the pane hidden or the vault locked: the value is forgotten. */
const props = defineProps<{ source: ContainerSource; id: string; names: string[]; shown: boolean }>();
const { t } = useI18n();
const ui = useUi();
const sorted = computed(() => [...props.names].sort((a, b) => a.localeCompare(b)));
const { value: revealed, load, drop } = useEphemeral<{ name: string; text: string }>(() => props.shown);
const toggle = (name: string) => (revealed.value?.name === name ? drop() : void load(async () => ({ name, text: await containerEnv(props.source, props.id, name) })).catch(ui.fail));
async function copy(name: string) {
  try {
    await copyText(await containerEnv(props.source, props.id, name));
    ui.ok(t("containers.env.copied"));
  } catch (e) {
    ui.fail(e);
  }
}
</script>
<template>
  <UiEmpty v-if="!names.length" small :title="t('containers.env.empty')" />
  <ul v-else class="px-3 py-1 text-xs">
    <li v-for="name in sorted" :key="name" class="flex min-h-7 items-start gap-2 border-b border-line py-0.5">
      <span class="selectable w-2/5 max-w-72 shrink-0 py-1 font-mono text-muted [overflow-wrap:anywhere]">{{ name }}</span>
      <span v-if="revealed?.name === name" class="selectable max-h-40 min-w-0 flex-1 overflow-y-auto whitespace-pre-wrap py-1 font-mono [overflow-wrap:anywhere]" data-test="env-value"><template v-if="revealed.text">{{ revealed.text }}</template><span v-else class="font-sans text-faint">{{ t("containers.env.blank") }}</span></span>
      <span v-else class="min-w-0 flex-1 py-1 text-faint"><span aria-hidden="true">••••••••</span><span class="sr-only">{{ t("containers.env.hidden") }}</span></span>
      <IconButton class="size-6!" :icon="revealed?.name === name ? EyeOff : Eye" :size="13" :label="t(revealed?.name === name ? 'containers.env.hide' : 'containers.env.show', { name })" @click="toggle(name)" />
      <IconButton class="size-6!" :icon="Copy" :size="13" :label="t('containers.env.copy', { name })" @click="copy(name)" />
    </li>
  </ul>
</template>
