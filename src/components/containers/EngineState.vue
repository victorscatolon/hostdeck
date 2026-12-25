<script setup lang="ts">
/** Why there is no list, and what the user can do about it. Nothing here runs a command. */
import { Copy, Power, ServerOff, ShieldAlert, Unplug } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { ContainerEngineState } from "@/ipc/bindings/ContainerEngineState";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import { copyText } from "@/lib/clipboard";
import { isMac, isWindows } from "@/lib/combo";
import { sourceHostId, startHelp } from "@/lib/containers/engine";
import { ENGINE_NAMES, placeName, sourceName } from "@/lib/containers/labels";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";

const props = defineProps<{ source: ContainerSource; state: ContainerEngineState | "gone"; opening: boolean; looking: boolean; error: AppError | null }>();
const emit = defineEmits<{ open: []; look: [] }>();
const { t } = useI18n();
const ui = useUi();
const desktop = isWindows || isMac;
const place = computed(() => placeName(props.source));
const engine = computed(() => ENGINE_NAMES[props.source.engine]);
const type = computed(() => props.source.place.type);
const help = computed(() => startHelp(props.source, desktop));
const GROUP = "sudo usermod -aG docker $USER";
const command = computed(() => {
  if (props.state === "stopped") return help.value.type === "command" ? help.value.command : null;
  return props.state === "denied" && props.source.engine === "docker" && !(type.value === "local" && desktop) ? GROUP : null;
});
const icon = computed(() => ({ stopped: ServerOff, denied: ShieldAlert, asleep: type.value === "host" ? Unplug : Power, gone: ServerOff, ready: ServerOff })[props.state]);
const title = computed(() => {
  if (props.state === "asleep") return t(type.value === "host" ? "containers.asleepHost" : "containers.asleepWsl", { name: place.value });
  if (props.state === "gone") return t("containers.gone", { name: sourceName(props.source) });
  return t(`containers.${props.state}`, { engine: engine.value });
});
const body = computed(() => {
  if (props.state === "asleep") return t(type.value === "host" ? "containers.asleepHostBody" : "containers.asleepWslBody");
  if (props.state === "gone") return t("containers.goneBody");
  if (props.state === "stopped") return t(command.value ? "containers.stoppedCommand" : "containers.stoppedDesktop", { name: place.value });
  if (props.source.engine === "podman") return t("containers.deniedPodman", { name: place.value });
  return t(command.value ? "containers.deniedGroup" : "containers.deniedDesktop", { name: place.value });
});
const notes = computed(() => {
  if (!command.value) return [];
  if (props.state === "stopped") return [t("containers.stoppedNote")];
  return [t("containers.deniedRoot"), t(type.value === "host" ? "containers.deniedLoginHost" : "containers.deniedLogin")];
});
async function copy() {
  await copyText(command.value!);
  ui.ok(t("containers.copied"));
}
const host = computed(() => useEntities().hostById.get(sourceHostId(props.source) ?? ""));
const reviewKey = () => host.value && props.error && ui.open("hostKeyChanged", { host: host.value, error: props.error, retry: () => emit("open") });
</script>
<template>
  <div class="h-full overflow-y-auto">
    <UiEmpty fill :icon="icon" :title="title" :body="body">
      <div class="flex w-full flex-col items-center gap-3">
        <div v-if="command" class="flex max-w-full items-center gap-1 rounded-md border border-line bg-raised py-1 pl-3 pr-1">
          <code class="min-w-0 text-left font-mono text-xs [overflow-wrap:anywhere]">{{ command }}</code>
          <IconButton :icon="Copy" :size="14" :label="t('containers.copyCommand')" @click="copy" />
        </div>
        <p v-for="n in notes" :key="n" class="text-xs text-muted">{{ n }}</p>
        <UiError v-if="error" class="w-full text-left" :error="error" inline>
          <button v-if="error.code === 'hostKeyChanged'" type="button" class="btn" @click="reviewKey">{{ t("hostKey.review") }}</button>
        </UiError>
        <button v-if="state === 'asleep'" type="button" class="btn btn-primary" :disabled="opening" @click="emit('open')">
          <UiSpinner v-if="opening" /><component :is="type === 'host' ? Unplug : Power" v-else :size="14" aria-hidden="true" />
          {{ t(opening ? (type === "host" ? "containers.opening" : "containers.waking") : type === "host" ? "containers.connect" : "containers.wake", { name: place }) }}
        </button>
        <button v-else type="button" class="btn" :disabled="looking" @click="emit('look')"><UiSpinner v-if="looking" />{{ t(state === "gone" ? "containers.lookAgain" : "common.retry") }}</button>
      </div>
    </UiEmpty>
  </div>
</template>
