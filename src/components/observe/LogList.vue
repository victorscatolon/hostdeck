<script setup lang="ts">
import { ChevronRight, Copy, Waypoints } from "@lucide/vue";
import { computed, onBeforeUnmount, reactive, ref, type ComponentPublicInstance } from "vue";
import { useI18n } from "vue-i18n";
import type { LogLevel } from "@/ipc/bindings/LogLevel";
import type { LogLine } from "@/ipc/bindings/LogLine";
import { logKeys } from "@/lib/observe/explore";
import { copy } from "@/lib/observe/explore-query";
import { fullMoment, shortMoment, useRows } from "@/lib/observe/explore-rows";
import AttributeList from "./explore/AttributeList.vue";

const props = defineProps<{ lines: LogLine[] }>();
const emit = defineEmits<{ trace: [traceId: string] }>();
const { t } = useI18n();
const ROW = 24;
/** Enough for any screen; the whole line is in the details. */
const PREVIEW = 600;
const box = ref<HTMLElement | null>(null);
const keys = computed(() => logKeys(props.lines));
const open = reactive(new Set<string>());
/** Height of the details of the open lines, measured once drawn. */
const measured = reactive(new Map<string, number>());
const heights = computed(() => keys.value.map((k) => (open.has(k) ? ROW + (measured.get(k) ?? 120) : ROW)));
const { drawn, offsets, total, active, onKey } = useRows(box, () => heights.value);

const observer = new ResizeObserver((entries) => {
  for (const { target } of entries) {
    const key = (target as HTMLElement).dataset.key;
    const height = (target as HTMLElement).offsetHeight;
    if (key && height) measured.set(key, height);
  }
});
onBeforeUnmount(() => observer.disconnect());
const measure = (el: Element | ComponentPublicInstance | null) => el instanceof HTMLElement && observer.observe(el);
function toggle(i: number) {
  active.value = i;
  const key = keys.value[i];
  if (!open.delete(key)) open.add(key);
}
const services = computed(() => props.lines.some((l) => l.service));
const LEVELS: Record<LogLevel, string> = { trace: "text-faint", debug: "text-faint", info: "text-muted", warn: "font-semibold text-text", error: "font-semibold text-danger", fatal: "font-semibold text-danger" };
const asText = (l: LogLine) => [new Date(l.atMs).toISOString(), l.level?.toUpperCase(), l.service, l.message].filter(Boolean).join(" ");
</script>
<template>
  <div ref="box" class="@container h-full overflow-y-auto" role="list" :aria-label="t('observe.explore.signal.logs')" @keydown="onKey">
    <div class="relative" :style="{ height: `${total}px` }">
      <div v-for="i in drawn" :key="keys[i]" role="listitem" :aria-setsize="lines.length" :aria-posinset="i + 1" class="absolute inset-x-0" :style="{ transform: `translateY(${offsets[i]}px)` }">
        <button
          type="button"
          :data-row="i"
          :tabindex="i === active ? 0 : -1"
          :aria-expanded="open.has(keys[i])"
          class="line flex h-6 w-full items-center gap-2 pl-1.5 pr-3 text-left font-mono text-xs hover:bg-hover"
          :class="open.has(keys[i]) && 'bg-hover'"
          @focus="active = i"
          @click="toggle(i)"
        >
          <ChevronRight :size="12" class="shrink-0 text-faint transition-transform" :class="open.has(keys[i]) && 'rotate-90'" aria-hidden="true" />
          <span class="shrink-0 tabular-nums text-muted">{{ shortMoment(lines[i].atMs, true) }}</span>
          <span class="w-10 shrink-0 text-2xs uppercase" :class="lines[i].level && LEVELS[lines[i].level!]">{{ lines[i].level ?? "" }}</span>
          <span v-if="services" class="hidden w-32 shrink-0 truncate text-muted @2xl:block">{{ lines[i].service }}</span>
          <span class="min-w-0 flex-1 truncate">{{ lines[i].message.slice(0, PREVIEW) }}</span>
          <Waypoints v-if="lines[i].traceId" :size="12" class="shrink-0 text-faint" :aria-label="t('observe.explore.hasTrace')" />
        </button>
        <div v-if="open.has(keys[i])" :ref="measure" :data-key="keys[i]" class="border-b border-line bg-panel px-3 pb-3 pl-6 pt-2">
          <div class="mb-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted">
            <span>{{ fullMoment(lines[i].atMs) }}</span>
            <span v-if="lines[i].service">{{ lines[i].service }}</span>
            <span class="flex-1" />
            <button v-if="lines[i].traceId" type="button" class="btn h-6! text-xs" @click="emit('trace', lines[i].traceId!)"><Waypoints :size="12" aria-hidden="true" />{{ t("observe.explore.seeTrace") }}</button>
            <button type="button" class="btn h-6! text-xs" @click="copy(asText(lines[i]))"><Copy :size="12" aria-hidden="true" />{{ t("common.copy") }}</button>
          </div>
          <pre class="mb-2 max-h-72 overflow-auto whitespace-pre-wrap font-mono text-xs [overflow-wrap:anywhere]">{{ lines[i].message }}</pre>
          <AttributeList :attributes="lines[i].attributes" />
        </div>
      </div>
    </div>
  </div>
</template>
<style scoped>
.line:focus-visible {
  outline-offset: -2px;
}
</style>
