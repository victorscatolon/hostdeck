<script setup lang="ts">
import { ArrowDownLeft, ArrowUpRight, Copy, X } from "@lucide/vue";
import { computed, nextTick, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useVirtualRows } from "@/components/notes/sidebar/virtual";
import IconButton from "@/components/ui/IconButton.vue";
import type { ApiDirection } from "@/ipc/bindings/ApiDirection";
import { formatJson } from "@/lib/api/format";
import { copyText } from "@/lib/clipboard";
import { formatBytes } from "@/lib/format";
import { includes } from "@/lib/fuzzy";
import { useUi } from "@/stores/ui";

export interface ListMessage {
  key: number;
  at: number;
  direction: ApiDirection | null;
  tag: string;
  text: string;
  size: number | null;
  binary: boolean;
}
const props = defineProps<{ items: ListMessage[]; label: string; dropped: number }>();
defineSlots<{ tools(): unknown }>();
const { t, locale } = useI18n();
const ui = useUi();
const ROW = 25;
const filter = ref("");
const direction = ref<"" | ApiDirection>("");
const shown = computed(() => props.items.filter((m) => (!direction.value || m.direction === direction.value) && (!filter.value.trim() || includes(`${m.tag} ${m.text.slice(0, 20_000)}`, filter.value))));
const box = ref<HTMLElement | null>(null);
const { start, end, total, onScroll, show } = useVirtualRows(box, () => shown.value.length, ROW);

/** Follows what arrives, until the user goes up to read. */
const follow = ref(true);
function scrolled() {
  onScroll();
  const el = box.value!;
  follow.value = el.scrollHeight - el.scrollTop - el.clientHeight < ROW * 1.5;
}
watch(() => [shown.value.length, props.items.at(-1)?.key], async () => {
  if (!follow.value) return;
  await nextTick();
  if (box.value) box.value.scrollTop = box.value.scrollHeight;
  onScroll();
});
const selectedKey = ref<number | null>(null);
const at = computed(() => shown.value.findIndex((m) => m.key === selectedKey.value));
const selected = computed(() => shown.value[at.value] as ListMessage | undefined);
const detail = computed(() => (selected.value ? (selected.value.binary ? selected.value.text : (selected.value.text.length < 500_000 && formatJson(selected.value.text)) || selected.value.text) : ""));
function onKey(e: KeyboardEvent) {
  const n = shown.value.length;
  if (!n) return;
  const to = e.key === "ArrowDown" ? Math.min(n - 1, at.value + 1) : e.key === "ArrowUp" ? Math.max(0, (at.value < 0 ? n : at.value) - 1) : e.key === "Home" ? 0 : e.key === "End" ? n - 1 : -1;
  if (e.key === "Escape") selectedKey.value = null;
  else if (to < 0) return;
  else {
    selectedKey.value = shown.value[to].key;
    follow.value = false;
    show(to);
  }
  e.preventDefault();
}
const time = (ms: number) => `${new Date(ms).toLocaleTimeString(locale.value, { hour12: false })}.${String(ms % 1000).padStart(3, "0")}`;
const oneLine = (s: string) => s.slice(0, 400).replace(/\s+/g, " ");
const directions = ["", "sent", "received"] as const;
const copy = () => copyText(selected.value!.text).then(() => ui.ok(t("secret.copied")), ui.fail);
</script>
<template>
  <div class="flex h-full min-h-0 flex-col">
    <div class="flex h-[32px] shrink-0 items-center gap-1.5 border-b border-line px-2">
      <input v-model="filter" type="text" class="field h-6! max-w-64 text-xs" :placeholder="t('api.pane.tree.filter')" :aria-label="t('api.pane.tree.filter')" spellcheck="false" @keydown.esc="filter = ''" />
      <div v-if="items.some((m) => m.direction)" role="group" :aria-label="t('api.pane.message.direction')" class="flex">
        <button v-for="d in directions" :key="d" type="button" class="h-6 rounded-sm px-2 text-xs text-muted hover:bg-hover aria-pressed:bg-accent-soft aria-pressed:text-text" :aria-pressed="direction === d" @click="direction = d">{{ t(`api.pane.message.${d || "all"}`) }}</button>
      </div>
      <span class="flex-1" /><slot name="tools" />
    </div>
    <p v-if="dropped" role="note" class="shrink-0 border-b border-line px-3 py-1 text-xs text-muted">{{ t("api.pane.message.dropped", { n: dropped }, dropped) }}</p>
    <div ref="box" role="listbox" tabindex="0" :aria-label="label" :aria-activedescendant="selected ? `msg-${selected.key}` : undefined" class="min-h-0 flex-1 overflow-y-auto focus-visible:-outline-offset-2" @scroll="scrolled" @keydown="onKey">
      <div class="relative" :style="{ height: `${total}px` }">
        <div v-for="(m, i) in shown.slice(start, end)" :id="`msg-${m.key}`" :key="m.key" role="option" :aria-selected="m.key === selectedKey" class="absolute inset-x-0 flex items-center gap-2 border-b border-line px-3 text-xs" :class="m.key === selectedKey ? 'bg-accent-soft' : 'hover:bg-hover'" :style="{ height: `${ROW}px`, top: `${(start + i) * ROW}px` }" @click="selectedKey = m.key === selectedKey ? null : m.key">
          <component :is="m.direction === 'sent' ? ArrowUpRight : ArrowDownLeft" v-if="m.direction" :size="13" class="shrink-0" :class="m.direction === 'sent' ? 'text-muted' : 'text-accent'" :aria-label="t(`api.pane.message.${m.direction}`)" />
          <span v-if="m.tag" class="max-w-32 shrink-0 truncate font-mono text-muted">{{ m.tag }}</span>
          <span class="min-w-0 flex-1 truncate font-mono" :class="m.binary && 'text-muted'">{{ m.binary ? t("api.pane.message.binary") : oneLine(m.text) }}</span>
          <span v-if="m.size !== null" class="shrink-0 tabular-nums text-muted">{{ formatBytes(m.size) }}</span>
          <time class="shrink-0 font-mono text-muted">{{ time(m.at) }}</time>
        </div>
      </div>
      <p v-if="items.length && !shown.length" class="px-3 py-3 text-muted">{{ t("sidebar.nothing") }}</p>
    </div>
    <div v-if="selected" class="flex max-h-[45%] shrink-0 flex-col border-t border-line bg-panel">
      <div class="flex h-7 shrink-0 items-center gap-2 pl-3 pr-1 text-xs text-muted"><span class="flex-1 truncate">{{ [selected.direction && t(`api.pane.message.${selected.direction}`), selected.tag, time(selected.at)].filter(Boolean).join(" · ") }}</span><IconButton class="size-6!" :icon="Copy" :size="12" :label="t('common.copy')" @click="copy" /><IconButton class="size-6!" :icon="X" :size="13" :label="t('common.close')" @click="selectedKey = null" /></div>
      <pre class="min-h-0 overflow-auto whitespace-pre-wrap px-3 pb-2 font-mono text-xs leading-relaxed [overflow-wrap:anywhere]" tabindex="0">{{ detail.slice(0, 200_000) }}</pre>
    </div>
  </div>
</template>
