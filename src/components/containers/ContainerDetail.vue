<script setup lang="ts">
import { Copy, SquareTerminal, X } from "@lucide/vue";
import { computed, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { ContainerDetail } from "@/ipc/bindings/ContainerDetail";
import type { ContainerItem } from "@/ipc/bindings/ContainerItem";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import { containerInspect } from "@/ipc/commands";
import { copyText } from "@/lib/clipboard";
import { shortId } from "@/lib/containers/resources";
import { toAppError } from "@/lib/errors";
import { formatDate, formatNumber } from "@/lib/format";
import EnvList from "./EnvList.vue";
import LogView from "./LogView.vue";
import StateMark from "./StateMark.vue";

export type DetailTab = "logs" | "info" | "env" | "mounts" | "networks";
/** `item` stays the last one known after the container is removed. */
const props = defineProps<{ source: ContainerSource; item: ContainerItem; gone: boolean; active: boolean }>();
const tab = defineModel<DetailTab>("tab", { required: true });
const emit = defineEmits<{ close: []; terminal: [] }>();
const { t } = useI18n();
const tabs = computed(() => (["logs", "info", "env", "mounts", "networks"] as const).map((id) => ({ id, label: t(`containers.detail.${id}`) })));

const detail = shallowRef<ContainerDetail | null>(null);
const error = shallowRef<AppError | null>(null);
let turn = 0;
async function load() {
  const mine = ++turn;
  error.value = null;
  try {
    const found = await containerInspect(props.source, props.item.id);
    if (mine === turn) detail.value = found;
  } catch (e) {
    if (mine === turn) error.value = toAppError(e);
  }
}
// The dates and the exit code change with the state. The logs do not need any of it.
watch(() => props.active && !props.gone && tab.value !== "logs" && props.item.state, (now) => now && void load(), { immediate: true });

/** Only to show: the core gives the arguments one by one. */
const quoted = (args: string[]) => args.map((a) => (/^[\w@%+=:,./-]+$/.test(a) ? a : JSON.stringify(a))).join(" ");
const facts = computed(() => {
  const d = detail.value;
  if (!d) return [];
  const f = (key: string, value: string, mono = false) => ({ key, label: t(`containers.detail.${key}`), value, mono });
  return [
    f("image", d.image, true),
    f("command", quoted(d.command), true),
    f("status", props.item.status),
    f("created", formatDate(d.createdAt)),
    f("started", formatDate(d.startedAt)),
    f("finished", formatDate(d.finishedAt)),
    f("exitCode", d.exitCode === null ? "" : String(d.exitCode)),
    f("restartPolicy", !d.restartPolicy || d.restartPolicy === "no" ? t("containers.detail.restartNone") : d.restartPolicy),
    f("restarts", formatNumber(d.restartCount)),
    f("id", d.id, true),
  ].filter((x) => x.value);
});
const logs = ref<InstanceType<typeof LogView> | null>(null);
defineExpose({ find: () => logs.value?.find() });
</script>
<template>
  <section class="flex h-full min-h-0 flex-col bg-bg" :aria-label="t('containers.detail.label', { name: item.name })">
    <header class="flex h-[34px] shrink-0 items-center gap-2 border-b border-line bg-panel pl-3 pr-1">
      <StateMark v-if="!gone" class="shrink-0" :item="item" compact />
      <h2 class="min-w-12 shrink truncate font-semibold" :title="item.name">{{ item.name }}</h2>
      <SegmentedTabs v-model="tab" class="flex-1" :items="tabs" :label="t('containers.detail.tabs')" />
      <IconButton :icon="SquareTerminal" :size="14" :label="`${t('containers.openTerminal')}: ${item.name}`" :disabled="gone || !active || item.state !== 'running'" @click="emit('terminal')" />
      <IconButton :icon="X" :size="14" :label="t('common.close')" @click="emit('close')" />
    </header>
    <p v-if="gone" role="status" class="shrink-0 border-b border-line bg-panel px-3 py-1 text-xs text-muted">{{ t("containers.detail.gone") }}</p>
    <!-- Kept while the other parts are open, so that coming back does not read everything again. -->
    <LogView v-show="tab === 'logs'" ref="logs" class="min-h-0 flex-1" :source="source" :item="item" :active="active && !gone && tab === 'logs'" />
    <div v-if="tab !== 'logs'" class="min-h-0 flex-1 overflow-y-auto">
      <UiError v-if="error && !gone" class="m-3" :error="error" inline @retry="load" />
      <p v-else-if="!detail" class="flex items-center gap-2 p-3 text-muted" role="status"><UiSpinner />{{ t("common.loading") }}</p>
      <dl v-else-if="tab === 'info'" class="px-3 py-1 text-xs">
        <div v-for="f in facts" :key="f.key" class="flex min-h-7 items-start gap-2 border-b border-line py-0.5">
          <dt class="w-32 shrink-0 py-1 text-muted">{{ f.label }}</dt>
          <dd class="selectable min-w-0 flex-1 py-1 [overflow-wrap:anywhere]" :class="f.mono && 'font-mono'">{{ f.key === "id" ? shortId(f.value) : f.value }}</dd>
          <IconButton v-if="f.mono" class="size-6!" :icon="Copy" :size="13" :label="`${t('common.copy')}: ${f.label}`" @click="copyText(f.value)" />
        </div>
      </dl>
      <EnvList v-else-if="tab === 'env'" :id="item.id" :source="source" :names="detail.env" :shown="active && !gone" />
      <template v-else-if="tab === 'mounts'">
        <UiEmpty v-if="!detail.mounts.length" small :title="t('containers.mounts.empty')" />
        <ul v-else class="px-3 py-1 text-xs">
          <li v-for="m in detail.mounts" :key="m.target" class="border-b border-line py-1.5">
            <p class="selectable font-mono [overflow-wrap:anywhere]"><span class="sr-only">{{ t("containers.mounts.target") }}: </span>{{ m.target }}</p>
            <p class="mt-0.5 flex gap-2 text-muted"><span class="shrink-0">{{ m.kind }} · {{ t(m.readOnly ? "containers.mounts.readOnly" : "containers.mounts.writable") }}</span><span class="selectable min-w-0 font-mono [overflow-wrap:anywhere]"><span class="sr-only">{{ t("containers.mounts.source") }}: </span>{{ m.source }}</span></p>
          </li>
        </ul>
      </template>
      <template v-else>
        <UiEmpty v-if="!detail.networks.length" small :title="t('containers.networks.empty')" />
        <ul v-else class="px-3 py-1 text-xs">
          <li v-for="n in detail.networks" :key="n.network" class="flex min-h-7 items-center gap-3 border-b border-line">
            <span class="selectable min-w-0 flex-1 truncate">{{ n.network }}</span>
            <span class="selectable shrink-0" :class="n.ipAddress ? 'font-mono' : 'text-faint'">{{ n.ipAddress ?? t("containers.networks.noAddress") }}</span>
          </li>
        </ul>
      </template>
    </div>
  </section>
</template>
