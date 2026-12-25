<script setup lang="ts">
import { ArrowDown, ArrowDownToLine, ArrowUp, Clock, Copy, Eraser, Pause, Play } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSearch from "@/components/ui/UiSearch.vue";
import type { ContainerItem } from "@/ipc/bindings/ContainerItem";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import { copyText } from "@/lib/clipboard";
import { isAlive } from "@/lib/containers/list";
import { logText, matchingRows, type LogChunk } from "@/lib/containers/logs";
import { useLogs } from "@/lib/containers/use-logs";
import { formatNumber } from "@/lib/format";
import { useUi } from "@/stores/ui";
import LogLines from "./LogLines.vue";

/** The component lives as long as the container shown: a change of container is another component. */
const props = defineProps<{ source: ContainerSource; item: ContainerItem; active: boolean }>();
const { t } = useI18n();
const ui = useUi();
const { source, item } = props;
const { chunks, received, phase, error, retry, clear } = useLogs({ source, id: item.id, active: () => props.active, running: () => isAlive(props.item) });

const TIMES = "ui.containerLogTimes";
const times = ref(localStorage.getItem(TIMES) === "1");
function toggleTimes() {
  times.value = !times.value;
  localStorage.setItem(TIMES, times.value ? "1" : "0");
}

const box = ref<HTMLElement | null>(null);
const content = ref<HTMLElement | null>(null);
/** What was on screen when it paused: new lines wait, so that the text does not move while it is read. */
const frozen = shallowRef<{ chunks: readonly LogChunk[]; received: number } | null>(null);
const shown = computed(() => frozen.value?.chunks ?? chunks.value);
const fresh = computed(() => (frozen.value ? received.value - frozen.value.received : 0));

let top = 0;
const toBottom = () => {
  if (!box.value) return;
  box.value.scrollTop = box.value.scrollHeight;
  top = box.value.scrollTop;
};
const pause = () => (frozen.value ??= { chunks: chunks.value, received: received.value });
async function follow() {
  frozen.value = null;
  await nextTick();
  toBottom();
}
/** Going up pauses, and reaching the end follows again. */
function onScroll() {
  const el = box.value;
  if (!el) return;
  const atEnd = el.scrollHeight - el.scrollTop - el.clientHeight < 4;
  if (el.scrollTop < top - 1 && !atEnd) pause();
  else if (atEnd && el.scrollTop > top && frozen.value) void follow();
  top = el.scrollTop;
}
watch(chunks, () => !frozen.value && toBottom(), { flush: "post" });
// The height also changes with the width of the pane, and when a block comes into view.
const observer = new ResizeObserver(() => !frozen.value && toBottom());
watch([box, content], (els) => els.forEach((el) => el && observer.observe(el)));
onBeforeUnmount(() => observer.disconnect());

const search = ref("");
const query = computed(() => search.value.trim());
const found = computed(() => matchingRows(shown.value, query.value));
const current = ref<number | null>(null);
const position = computed(() => (current.value === null ? 0 : found.value.indexOf(current.value) + 1));
watch(query, () => (current.value = null));
async function go(by: 1 | -1) {
  const list = found.value;
  if (!list.length) return;
  pause();
  const at = current.value === null ? -1 : list.indexOf(current.value);
  // The newest first: it is what is on screen.
  current.value = list[at < 0 ? list.length - 1 : (at + by + list.length) % list.length];
  await nextTick();
  box.value?.querySelector(`[data-line="${current.value}"]`)?.scrollIntoView({ block: "center" });
  top = box.value?.scrollTop ?? 0;
}
const holds = (c: LogChunk) => (current.value !== null && c.rows.length && c.rows[0].id <= current.value && c.rows.at(-1)!.id >= current.value ? current.value : null);

async function copy() {
  const picked = getSelection();
  const own = picked && !picked.isCollapsed && box.value?.contains(picked.anchorNode) ? picked.toString() : "";
  await copyText(own || logText(shown.value, times.value));
  ui.ok(t("containers.logs.copied"));
}
function empty() {
  clear();
  void follow();
}
const input = ref<InstanceType<typeof UiSearch> | null>(null);
defineExpose({ find: () => input.value?.select() });
</script>
<template>
  <div class="flex h-full min-h-0 flex-col">
    <div class="flex shrink-0 flex-wrap items-center gap-x-0.5 gap-y-1 border-b border-line px-2 py-1">
      <UiSearch ref="input" v-model="search" :label="t('containers.logs.search')" @keydown.enter.prevent="go($event.shiftKey ? 1 : -1)" />
      <template v-if="query">
        <span class="min-w-12 px-1.5 text-center text-xs tabular-nums text-muted" role="status">{{ t("containers.logs.count", { n: position, total: formatNumber(found.length) }) }}</span>
        <IconButton :icon="ArrowUp" :size="14" :label="t('containers.logs.previous')" :disabled="!found.length" @click="go(-1)" />
        <IconButton :icon="ArrowDown" :size="14" :label="t('containers.logs.next')" :disabled="!found.length" @click="go(1)" />
      </template>
      <span class="flex-1" />
      <IconButton :icon="frozen ? Play : Pause" :size="14" :label="t(frozen ? 'containers.logs.follow' : 'containers.logs.pause')" @click="frozen ? follow() : pause()" />
      <IconButton :icon="Clock" :size="14" :label="t('containers.logs.times')" :aria-pressed="times" @click="toggleTimes" />
      <IconButton :icon="Copy" :size="14" :label="t('containers.logs.copy')" :disabled="!shown.length" @click="copy" />
      <IconButton :icon="Eraser" :size="14" :label="t('containers.logs.clear')" :disabled="!shown.length" @click="empty" />
    </div>
    <div class="relative min-h-0 flex-1">
      <div ref="box" tabindex="0" role="log" aria-live="off" :aria-label="t('containers.detail.logs')" class="selectable h-full overflow-y-auto font-mono text-xs leading-[18px] focus-visible:-outline-offset-2" @scroll.passive="onScroll">
        <div ref="content" class="py-1">
          <LogLines v-for="c in shown" :key="c.id" :rows="c.rows" :query="query" :times="times" :current="holds(c)" />
        </div>
      </div>
      <p v-if="!shown.length && !error && phase !== 'ended'" class="absolute inset-x-0 top-6 text-center text-muted" role="status">{{ t("containers.logs.waiting") }}</p>
      <button v-if="frozen" type="button" class="btn absolute bottom-3 right-5 shadow-pop" @click="follow"><ArrowDownToLine :size="13" aria-hidden="true" />{{ fresh ? t("containers.logs.newLines", { n: formatNumber(fresh) }, fresh) : t("containers.logs.toEnd") }}</button>
    </div>
    <UiError v-if="error && active" class="m-2 shrink-0" :error="error" inline @retry="retry" />
    <p v-else-if="phase === 'ended' && !isAlive(props.item)" class="shrink-0 border-t border-line bg-panel px-3 py-1 text-xs text-muted" role="status">{{ t("containers.logs.ended") }}</p>
  </div>
</template>
