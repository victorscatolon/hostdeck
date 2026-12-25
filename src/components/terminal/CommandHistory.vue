<script setup lang="ts">
import { Copy, Play, Trash2 } from "@lucide/vue";
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import type { CommandHistoryItem } from "@/ipc/bindings/CommandHistoryItem";
import { terminalHistory, terminalHistoryClear, type HistoryScope } from "@/ipc/commands";
import { copyText } from "@/lib/clipboard";
import { formatDate } from "@/lib/format";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import { usePrefs } from "@/stores/prefs";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

const props = defineProps<{ hostId: string | null; /** Only the history of all of them makes sense here. */ onlyAll?: boolean; stamp: number; disabled: boolean }>();
const emit = defineEmits<{ insert: [text: string]; run: [text: string] }>();
const { t } = useI18n();
const entities = useEntities();
const prefs = usePrefs();
const tabs = useTabs();
const ui = useUi();
const { error, submit } = useSubmit();
const search = ref("");
const everywhere = ref(props.onlyAll);
const items = ref<CommandHistoryItem[] | null>(null);
const scope = computed((): HistoryScope => (everywhere.value ? { type: "all" } : props.hostId ? { type: "host", hostId: props.hostId } : { type: "local" }));
const nameOf = (id: string | null) => (id ? (entities.hostById.get(id)?.name ?? t("host.missing")) : t("terminal.local"));
const load = () => submit(async () => void (items.value = await terminalHistory(scope.value, search.value.trim(), 200)));
let timer: ReturnType<typeof setTimeout> | undefined;
watch([search, () => props.stamp], () => {
  clearTimeout(timer);
  timer = setTimeout(load, 200);
});
watch(scope, load, { immediate: true });
onBeforeUnmount(() => clearTimeout(timer));
async function clear() {
  const body = everywhere.value ? t("terminal.historyClearAll") : t("terminal.historyClearHere", { name: nameOf(props.hostId) });
  if (!(await ui.confirm({ title: t("terminal.historyClearTitle"), body, confirmLabel: t("terminal.historyClear"), danger: true }))) return;
  await submit(() => terminalHistoryClear(scope.value));
  await load();
}
</script>
<template>
  <div class="flex h-full flex-col">
    <div class="flex items-center gap-1 p-1.5 pb-1">
      <input v-model="search" type="text" class="field" :placeholder="t('terminal.historySearch')" :aria-label="t('terminal.historySearch')" />
      <IconButton :icon="Trash2" :size="14" :label="t('terminal.historyClear')" :disabled="!items?.length" @click="clear" />
    </div>
    <div v-if="!props.onlyAll" role="group" class="flex gap-0.5 px-1.5 pb-1.5" :aria-label="t('terminal.history')">
      <button v-for="all in [false, true]" :key="String(all)" type="button" class="btn btn-quiet h-6! text-xs" :class="everywhere === all && 'bg-accent-soft!'" :aria-pressed="everywhere === all" @click="everywhere = all">{{ t(all ? "terminal.historyAll" : "terminal.historyHere") }}</button>
    </div>
    <UiError v-if="error" class="m-2" :error="error" inline @retry="load" />
    <UiEmpty v-else-if="!prefs.value.terminalHistory && !items?.length" small :title="t('terminal.historyOff')" :body="t('terminal.historyOffBody')">
      <button type="button" class="btn" @click="tabs.openSingleton('settings')">{{ t("actions.openSettings") }}</button>
    </UiEmpty>
    <p v-else-if="items && !items.length && search" class="px-3 py-4 text-muted">{{ t("sidebar.nothing") }}</p>
    <UiEmpty v-else-if="items && !items.length" small :title="t('terminal.historyEmpty')" :body="t('terminal.historyEmptyBody')" />
    <ul v-else class="min-h-0 flex-1 overflow-y-auto border-t border-line">
      <li v-for="h in items" :key="h.id" class="group flex items-start border-b border-line pr-1 hover:bg-hover">
        <button type="button" class="min-w-0 flex-1 px-2.5 py-1.5 text-left focus-visible:-outline-offset-2" :disabled="disabled" :aria-label="t('terminal.insertNamed', { name: h.command })" :title="h.command" @click="emit('insert', h.command)">
          <span class="line-clamp-3 whitespace-pre-wrap break-all font-mono text-xs">{{ h.command }}</span>
          <span class="mt-0.5 block truncate text-2xs text-muted">{{ formatDate(h.executedAt) }}<template v-if="everywhere"> · {{ nameOf(h.hostId) }}</template></span>
        </button>
        <span class="mt-1 flex shrink-0">
          <IconButton class="opacity-0 focus-visible:opacity-100 group-hover:opacity-100" :icon="Copy" :size="13" :label="t('common.copy')" @click="copyText(h.command)" />
          <IconButton :icon="Play" :size="13" :label="t('terminal.runNamed', { name: h.command })" :disabled="disabled" @click="emit('run', h.command)" />
        </span>
      </li>
    </ul>
  </div>
</template>
