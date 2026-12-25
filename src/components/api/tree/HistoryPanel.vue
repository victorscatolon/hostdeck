<script setup lang="ts">
import { Trash2 } from "@lucide/vue";
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import type { ApiHistoryItem } from "@/ipc/bindings/ApiHistoryItem";
import { apiHistory, apiHistoryClear } from "@/ipc/commands";
import { methodClass, methodLabel } from "@/lib/api/method";
import { statusTone } from "@/lib/api/response";
import { shortUrl } from "@/lib/api/url";
import { formatDate, formatDuration } from "@/lib/format";
import { useSubmit } from "@/lib/use-form";
import { usePrefs } from "@/stores/prefs";
import { useUi } from "@/stores/ui";

/** `stamp` changes after each send. */
const props = defineProps<{ collectionId: string; stamp: number }>();
const emit = defineEmits<{ open: [id: string] }>();
const { t } = useI18n();
const ui = useUi();
const prefs = usePrefs();
const { error, submit } = useSubmit();
const search = ref("");
const items = ref<ApiHistoryItem[] | null>(null);
const load = () => submit(async () => void (items.value = await apiHistory(props.collectionId, search.value, 200)));
let timer: ReturnType<typeof setTimeout> | undefined;
watch([search, () => props.stamp], () => {
  clearTimeout(timer);
  timer = setTimeout(load, 200);
});
onMounted(load);
onBeforeUnmount(() => clearTimeout(timer));
async function clear() {
  if (!(await ui.confirm({ title: t("api.pane.history.clearTitle"), body: t("common.cannotUndo"), confirmLabel: t("api.pane.history.clear"), danger: true }))) return;
  await submit(() => apiHistoryClear(props.collectionId));
  await load();
}
const bad = (h: ApiHistoryItem) => h.status === null || statusTone(h.status) === "error";
</script>
<template>
  <div class="flex h-full flex-col">
    <div class="flex items-center gap-1 p-1.5"><input v-model="search" type="text" class="field h-6 text-xs" :placeholder="t('api.pane.history.search')" :aria-label="t('api.pane.history.search')" spellcheck="false" /><IconButton :icon="Trash2" :size="13" :label="t('api.pane.history.clear')" :disabled="!items?.length" @click="clear" /></div>
    <UiError v-if="error" class="m-2" :error="error" inline @retry="load" />
    <UiEmpty v-else-if="items && !items.length" small :title="t(search ? 'sidebar.nothing' : prefs.value.apiHistory ? 'api.pane.history.empty' : 'api.pane.history.off')" :body="search ? undefined : t(prefs.value.apiHistory ? 'api.pane.history.emptyBody' : 'api.pane.history.offBody')" />
    <ul v-else class="min-h-0 flex-1 overflow-y-auto">
      <li v-for="h in items" :key="h.id"><button type="button" class="block w-full border-b border-line px-2.5 py-1.5 text-left hover:bg-hover focus-visible:-outline-offset-2" :title="h.error ?? h.url" @click="emit('open', h.id)">
        <span class="flex items-baseline gap-1.5"><span class="shrink-0 font-mono text-2xs font-semibold" :class="methodClass(h.method)">{{ methodLabel(h.method) }}</span><span class="min-w-0 flex-1 truncate">{{ h.name || shortUrl(h.url) }}</span><span class="shrink-0 font-mono text-xs tabular-nums" :class="bad(h) ? 'text-danger' : 'text-muted'">{{ h.status ?? t("api.pane.history.failed") }}</span></span>
        <span class="mt-0.5 block truncate text-2xs text-muted">{{ [formatDate(h.at), formatDuration(h.elapsedMs), h.environment].filter(Boolean).join(" · ") }}</span>
      </button></li>
    </ul>
  </div>
</template>
