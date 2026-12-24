<script setup lang="ts">
import { CircleX, Trash2 } from "@lucide/vue";
import { onMounted, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import type { QueryHistoryItem } from "@/ipc/bindings/QueryHistoryItem";
import { dbHistory, dbHistoryClear } from "@/ipc/commands";
import { formatDate, formatDuration, formatNumber } from "@/lib/format";
import { useSubmit } from "@/lib/use-form";
import { useUi } from "@/stores/ui";
const props = defineProps<{ connectionId: string; stamp: number }>();
const emit = defineEmits<{ use: [sql: string] }>();
const { t } = useI18n();
const ui = useUi();
const { error, submit } = useSubmit();
const search = ref("");
const items = ref<QueryHistoryItem[] | null>(null);
const load = () => submit(async () => void (items.value = await dbHistory(props.connectionId, search.value, 200)));
let timer: ReturnType<typeof setTimeout> | undefined;
watch([search, () => props.stamp], () => {
  clearTimeout(timer);
  timer = setTimeout(load, 200);
});
onMounted(load);
onBeforeUnmount(() => clearTimeout(timer));
async function clear() {
  if (!(await ui.confirm({ title: t("history.clearTitle"), body: t("common.cannotUndo"), confirmLabel: t("history.clear"), danger: true }))) return;
  await submit(() => dbHistoryClear(props.connectionId));
  await load();
}
</script>
<template>
  <div class="flex h-full flex-col">
    <div class="flex items-center gap-1 p-1.5"><input v-model="search" type="text" class="field h-6 text-xs" :placeholder="t('history.search')" :aria-label="t('history.search')" /><IconButton :icon="Trash2" :size="13" :label="t('history.clear')" :disabled="!items?.length" @click="clear" /></div>
    <UiError v-if="error" class="m-2" :error="error" inline @retry="load" />
    <UiEmpty v-else-if="items && !items.length" small :title="t(search ? 'sidebar.nothing' : 'history.empty')" />
    <ul v-else class="min-h-0 flex-1 overflow-y-auto">
      <li v-for="h in items" :key="h.id"><button type="button" class="block w-full border-b border-line px-2.5 py-1.5 text-left hover:bg-hover focus-visible:-outline-offset-2" :title="h.error ?? h.sql" @click="emit('use', h.sql)">
        <span class="line-clamp-2 break-all font-mono text-xs">{{ h.sql }}</span>
        <span class="mt-0.5 flex items-center gap-1 text-2xs text-muted"><CircleX v-if="h.error" :size="11" class="text-danger" :aria-label="t('history.failed')" />{{ formatDate(h.executedAt) }} · {{ formatDuration(h.elapsedMs) }}<template v-if="!h.error"> · {{ t("results.rows", { n: formatNumber(h.rows) }, h.rows) }}</template></span>
      </button></li>
    </ul>
  </div>
</template>
