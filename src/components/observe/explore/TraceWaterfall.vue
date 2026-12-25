<script setup lang="ts">
import { ChevronDown, ChevronRight, ChevronsDownUp, ChevronsUpDown, CircleAlert, Unlink, X } from "@lucide/vue";
import { computed, nextTick, ref, useId, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import type { Trace } from "@/ipc/bindings/Trace";
import { useVirtual } from "@/lib/notes/base/virtual";
import { spanPlace, spanTime, spanTree, traceBounds, visibleSpans, type SpanNode } from "@/lib/observe/explore";
import AttributeList from "./AttributeList.vue";

const props = defineProps<{ trace: Trace }>();
const emit = defineEmits<{ service: [name: string] }>();
const { t } = useI18n();
const ROW = 26;
const MAX_INDENT = 14;
const uid = useId();
const box = ref<HTMLElement | null>(null);
const roots = computed(() => spanTree(props.trace.spans));
const bounds = computed(() => traceBounds(props.trace.spans));
const errors = computed(() => props.trace.spans.filter((s) => s.error).length);
const collapsed = ref<Set<number>>(new Set());
const rows = computed(() => visibleSpans(roots.value, collapsed.value));
const { range, total, reveal } = useVirtual(box, () => rows.value.map(() => ROW));
const active = ref(0);
/** Span whose details are open. */
const selected = ref<SpanNode | null>(null);
watch(() => props.trace, () => {
  collapsed.value = new Set();
  active.value = 0;
  selected.value = null;
});
const drawn = computed(() => {
  const [first, end] = range.value;
  const list = Array.from({ length: Math.max(0, end - first) }, (_, i) => first + i);
  // The one `aria-activedescendant` points to has to exist.
  return active.value < rows.value.length && (active.value < first || active.value >= end) ? [...list, active.value] : list;
});
const siblings = computed(() => {
  const map = new Map<number, [at: number, of: number]>();
  const put = (list: SpanNode[]) => list.forEach((n, i) => map.set(n.key, [i + 1, list.length]));
  put(roots.value);
  for (const n of rows.value) if (n.children.length) put(n.children);
  return map;
});
const TICKS = [0, 0.25, 0.5, 0.75];
const at = (i: number) => rows.value[i];

function setCollapsed(key: number, on: boolean) {
  const next = new Set(collapsed.value);
  if (on) next.add(key);
  else next.delete(key);
  collapsed.value = next;
}
function go(i: number) {
  active.value = Math.min(rows.value.length - 1, Math.max(0, i));
  reveal(active.value);
}
/** Keeps the cursor on a span when rows above it appear or go away. */
function stay(n: SpanNode, change: () => void) {
  change();
  go(Math.max(0, rows.value.findIndex((x) => x.key === n.key)));
}
function parentIndex(i: number) {
  for (let p = i - 1; p >= 0; p--) if (rows.value[p].depth < rows.value[i].depth) return p;
  return i;
}
function select(n: SpanNode) {
  selected.value = n;
  emit("service", n.span.service);
}
function onKey(e: KeyboardEvent) {
  const n = at(active.value);
  if (!n || e.altKey || e.ctrlKey || e.metaKey) return;
  const closed = collapsed.value.has(n.key);
  if (e.key === "ArrowDown") go(active.value + 1);
  else if (e.key === "ArrowUp") go(active.value - 1);
  else if (e.key === "PageDown") go(active.value + 15);
  else if (e.key === "PageUp") go(active.value - 15);
  else if (e.key === "Home") go(0);
  else if (e.key === "End") go(rows.value.length - 1);
  else if (e.key === "ArrowRight") {
    if (n.children.length && closed) setCollapsed(n.key, false);
    else if (n.children.length) go(active.value + 1);
  } else if (e.key === "ArrowLeft") {
    if (n.children.length && !closed) setCollapsed(n.key, true);
    else go(parentIndex(active.value));
  } else if (e.key === "Enter" || e.key === " ") {
    if (selected.value?.key === n.key) selected.value = null;
    else select(n);
  } else if (e.key === "Escape" && selected.value) selected.value = null;
  else return;
  e.preventDefault();
  e.stopPropagation();
}
function pick(i: number) {
  active.value = i;
  select(at(i));
}
const collapseAll = () => stay(at(active.value), () => (collapsed.value = new Set(rows.value.filter((n) => n.children.length && n.depth > 0).map((n) => n.key))));
const expandAll = () => stay(at(active.value), () => (collapsed.value = new Set()));
/** The next one after the cursor, opening what hides it. */
async function nextError() {
  const all = visibleSpans(roots.value, new Set());
  const from = all.findIndex((n) => n.key === at(active.value)?.key);
  const next = [...all.slice(from + 1), ...all.slice(0, from + 1)].find((n) => n.span.error);
  if (!next) return;
  const index = all.indexOf(next);
  const open = new Set(collapsed.value);
  for (let i = index - 1, depth = next.depth; i >= 0 && depth > 0; i--) if (all[i].depth < depth) {
    depth = all[i].depth;
    open.delete(all[i].key);
  }
  collapsed.value = open;
  await nextTick();
  go(rows.value.findIndex((n) => n.key === next.key));
  select(next);
  box.value?.focus();
}
const place = (n: SpanNode) => spanPlace(n.span, bounds.value);
const describe = (n: SpanNode) =>
  [n.span.name, n.span.service, spanTime(n.span.durationMs), n.span.error && t("observe.explore.withError"), n.orphan && t("observe.explore.orphan")].filter(Boolean).join(", ");
</script>
<template>
  <div class="@container flex h-full min-h-0 flex-col">
    <div class="flex h-8 shrink-0 items-center gap-1 border-b border-line px-2 text-xs text-muted">
      <span class="px-1 tabular-nums">{{ t("observe.explore.spans", { n: trace.spans.length }, trace.spans.length) }}</span>
      <button v-if="errors" type="button" class="btn btn-quiet h-6! px-1.5! text-xs text-danger!" :title="t('observe.explore.nextError')" @click="nextError"><CircleAlert :size="12" aria-hidden="true" />{{ t("observe.explore.errorsIn", { n: errors }, errors) }}</button>
      <span v-if="trace.truncated">· {{ t("observe.explore.traceTruncated") }}</span>
      <span class="flex-1" />
      <IconButton :icon="ChevronsUpDown" :size="13" :label="t('observe.explore.expandAll')" @click="expandAll" />
      <IconButton :icon="ChevronsDownUp" :size="13" :label="t('observe.explore.collapseAll')" @click="collapseAll" />
    </div>
    <div class="flex min-h-0 flex-1 flex-col @4xl:flex-row">
      <div class="flex min-h-0 min-w-0 flex-1 flex-col">
        <div class="waterfall h-6 shrink-0 border-b border-line text-2xs text-faint" aria-hidden="true">
          <span class="pl-3 leading-6">{{ t("observe.explore.span") }}</span>
          <span class="pr-2.5 text-right leading-6">{{ t("observe.explore.duration") }}</span>
          <span class="relative mr-3"><span v-for="f in TICKS" :key="f" class="absolute inset-y-0 border-l border-line pl-1 leading-6 tabular-nums" :style="{ left: `${f * 100}%` }">{{ spanTime(bounds.duration * f) }}</span></span>
        </div>
        <div
          ref="box"
          class="rows min-h-0 flex-1 overflow-y-auto"
          role="tree"
          tabindex="0"
          :aria-label="t('observe.explore.waterfall')"
          :aria-activedescendant="rows.length ? `${uid}-${at(active)?.key}` : undefined"
          @keydown="onKey"
        >
          <div class="relative" :style="{ height: `${total}px` }">
            <div
              v-for="i in drawn"
              :id="`${uid}-${at(i).key}`"
              :key="at(i).key"
              role="treeitem"
              :aria-level="at(i).depth + 1"
              :aria-posinset="siblings.get(at(i).key)?.[0]"
              :aria-setsize="siblings.get(at(i).key)?.[1]"
              :aria-expanded="at(i).children.length ? !collapsed.has(at(i).key) : undefined"
              :aria-selected="selected?.key === at(i).key"
              :aria-label="describe(at(i))"
              :title="describe(at(i))"
              class="waterfall group/span absolute inset-x-0 hover:bg-hover"
              :class="[selected?.key === at(i).key && 'bg-accent-soft!', i === active && 'cursor']"
              :style="{ height: `${ROW}px`, transform: `translateY(${i * ROW}px)` }"
              @click="pick(i)"
            >
              <span class="flex min-w-0 items-center gap-1 pr-2" :style="{ paddingLeft: `${6 + Math.min(at(i).depth, MAX_INDENT) * 12}px` }">
                <button v-if="at(i).children.length" type="button" tabindex="-1" class="grid size-4 shrink-0 place-items-center rounded-sm text-muted hover:text-text" :aria-label="t(collapsed.has(at(i).key) ? 'observe.explore.expand' : 'observe.explore.collapse', { name: at(i).span.name })" @click.stop="active = i; setCollapsed(at(i).key, !collapsed.has(at(i).key))">
                  <component :is="collapsed.has(at(i).key) ? ChevronRight : ChevronDown" :size="13" aria-hidden="true" />
                </button>
                <span v-else class="w-4 shrink-0" />
                <CircleAlert v-if="at(i).span.error" :size="13" class="shrink-0 text-danger" aria-hidden="true" />
                <Unlink v-if="at(i).orphan" :size="12" class="shrink-0 text-faint" aria-hidden="true" />
                <span class="min-w-0 truncate" :class="at(i).span.error && 'font-semibold'">{{ at(i).span.name }}</span>
                <span class="hidden min-w-8 flex-1 truncate text-xs text-muted @2xl:block">{{ at(i).span.service }}</span>
                <span v-if="collapsed.has(at(i).key)" class="shrink-0 text-2xs" :class="at(i).errorsBelow ? 'font-semibold text-danger' : 'text-faint'">{{ at(i).errorsBelow ? t("observe.explore.errorsIn", { n: at(i).errorsBelow }, at(i).errorsBelow) : "…" }}</span>
              </span>
              <span class="pr-2.5 text-right text-xs leading-[26px] tabular-nums text-muted">{{ spanTime(at(i).span.durationMs) }}</span>
              <span class="relative mr-3">
                <span v-for="f in TICKS" :key="f" class="absolute inset-y-0 border-l border-line/60" :style="{ left: `${f * 100}%` }" />
                <span class="bar absolute top-[8px] h-2.5 min-w-[3px] rounded-[2px]" :style="{ left: `min(${place(at(i)).left * 100}%, 100% - 3px)`, width: `${place(at(i)).width * 100}%`, background: at(i).span.error ? 'var(--danger)' : 'var(--tag-blue)' }" />
              </span>
            </div>
          </div>
        </div>
      </div>
      <aside v-if="selected" class="max-h-[45%] shrink-0 overflow-y-auto border-t border-line px-3 py-2.5 @4xl:max-h-none @4xl:w-[340px] @4xl:border-l @4xl:border-t-0" :aria-label="t('observe.explore.spanDetails')">
        <div class="mb-1.5 flex items-start gap-2">
          <h3 class="selectable min-w-0 flex-1 font-semibold [overflow-wrap:anywhere]">{{ selected.span.name }}</h3>
          <IconButton class="-mr-1 -mt-1" :icon="X" :size="14" :label="t('common.close')" @click="selected = null; box?.focus()" />
        </div>
        <dl class="mb-3 grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-xs [&_dt]:text-muted">
          <dt>{{ t("observe.explore.service") }}</dt>
          <dd class="selectable [overflow-wrap:anywhere]">{{ selected.span.service }}</dd>
          <dt>{{ t("observe.explore.duration") }}</dt>
          <dd class="tabular-nums">{{ spanTime(selected.span.durationMs) }}</dd>
          <dt>{{ t("observe.explore.startsAt") }}</dt>
          <dd class="tabular-nums">+{{ spanTime(selected.span.startMs - bounds.start) }}</dd>
          <template v-if="selected.span.error"><dt>{{ t("observe.explore.state") }}</dt><dd class="flex items-center gap-1 text-danger"><CircleAlert :size="12" aria-hidden="true" />{{ t("observe.explore.withError") }}</dd></template>
          <template v-if="selected.orphan"><dt>{{ t("observe.explore.parent") }}</dt><dd>{{ t("observe.explore.orphan") }}</dd></template>
        </dl>
        <AttributeList :attributes="selected.span.attributes" />
      </aside>
    </div>
  </div>
</template>
<style scoped>
.waterfall {
  display: grid;
  grid-template-columns: minmax(140px, 40%) 64px minmax(0, 1fr);
}
.rows:focus-visible {
  outline-offset: -2px;
}
.rows:focus-visible .cursor {
  box-shadow: inset 2px 0 0 var(--accent);
  background: var(--hover);
}
@media (forced-colors: active) {
  .bar {
    forced-color-adjust: none;
  }
}
</style>
