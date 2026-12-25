<script setup lang="ts">
import { ChartLine, Clock, Copy, Database, EllipsisVertical, ExternalLink, Folder, GripVertical, Pencil, RefreshCw, SquareTerminal, Trash2, TriangleAlert } from "@lucide/vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import EnvBadge from "@/components/EnvBadge.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { DashboardVariable } from "@/ipc/bindings/DashboardVariable";
import type { ErrorGroup } from "@/ipc/bindings/ErrorGroup";
import type { ObserveQuery } from "@/ipc/bindings/ObserveQuery";
import type { Widget } from "@/ipc/bindings/Widget";
import { openDatabase, openFiles, openTerminal } from "@/lib/actions";
import { isSsh } from "@/lib/host";
import { deleteWidget } from "@/lib/observe/dashboards";
import { webUrl } from "@/lib/observe/explore";
import { openWeb } from "@/lib/observe/explore-query";
import { formatMoment } from "@/lib/observe/format";
import { newQuery } from "@/lib/observe/parse";
import { prepareWidget, requestOf } from "@/lib/observe/prepare";
import { useWidgetQuery } from "@/lib/observe/refresh";
import { sourceEnv, sourceHost, sourceName } from "@/lib/observe/sources";
import { expandText } from "@/lib/observe/variables";
import { SIGNAL_OF } from "@/lib/observe/widgets";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import RefPicker from "./RefPicker.vue";
import WidgetView from "./WidgetView.vue";

const props = defineProps<{
  widget: Widget;
  variables: DashboardVariable[];
  minutes: number;
  /** Seen and with the vault open: only then does it ask. */
  active: boolean;
  /** Counters: each change is a refresh by the clock or by the user. */
  autoTick: number;
  manualTick: number;
  editing: boolean;
  movable: boolean;
}>();
const emit = defineEmits<{ grab: [mode: "move" | "resize", event: PointerEvent]; nudge: [mode: "move" | "resize", x: number, y: number]; source: [ref: NonNullable<Widget["source"]>] }>();
const { t } = useI18n();
const entities = useEntities();
const tabs = useTabs();
const ui = useUi();
const { loaded, error, busy, run, cancel, reset } = useWidgetQuery();

const title = computed(() => expandText(props.widget.title, props.variables));
const prepared = computed(() => prepareWidget(props.widget, props.variables));
const asked = computed(() => (prepared.value.ok ? JSON.stringify([prepared.value.source, prepared.value.query]) : null));
let query: string | null = null;
let period = 0;
watch([() => props.active, asked, () => props.minutes], () => {
  if (asked.value === null) {
    query = null;
    return reset();
  }
  if (!props.active || (query === asked.value && period === props.minutes)) return;
  // The answer to another query says nothing about this one; that of another period stays until the new one arrives.
  if (query !== asked.value) reset();
  query = asked.value;
  period = props.minutes;
  ask("replace");
}, { immediate: true });
function ask(mode: "auto" | "manual" | "replace") {
  if (prepared.value.ok && props.active) void run(requestOf(prepared.value, props.minutes), mode);
}
watch(() => props.autoTick, () => ask("auto"));
watch(() => props.manualTick, () => ask("manual"));

const problem = computed(() => {
  const p = prepared.value;
  if (p.ok) return null;
  if (p.reason === "variable") return t(`observe.dashboard.variable.${p.problem.reason}`, { name: `$${p.problem.name}` });
  if (p.reason === "noSource") return props.widget.sourceHint ? t("observe.dashboard.chooseSourceHint", { name: props.widget.sourceHint }) : t("observe.dashboard.chooseSource");
  return t(`observe.dashboard.problem.${p.reason}`);
});
const signals = computed(() => [SIGNAL_OF[props.widget.kind]]);
const confirming = ref(false);
async function accept() {
  confirming.value = true;
  await entities.save("widget", { ...props.widget, needsReview: false }).catch(ui.fail);
  confirming.value = false;
}
const age = computed(() => (loaded.value ? formatMoment(loaded.value.at, 86_400_001) : ""));

// Ways out of the widget
const hostId = computed(() => props.widget.hostId ?? sourceHost(props.widget.source));
const explore = (change: Partial<ObserveQuery> = {}) => {
  const base = prepared.value.ok ? prepared.value.query : props.widget.query;
  tabs.open({ kind: "explore", source: props.widget.source, query: JSON.parse(JSON.stringify({ ...base, ...change })) as ObserveQuery, minutes: props.minutes });
};
const openTrace = (traceId: string) => explore({ ...newQuery("traces"), dataSource: props.widget.query.dataSource, filters: { ...newQuery().filters, traceId } });
const openError = (group: ErrorGroup) => explore({ ...newQuery("errors"), filters: { ...props.widget.query.filters, service: group.service ?? "", text: group.kind } });
const edit = () => ui.open("observeWidget", { value: props.widget, minutes: props.minutes });
const duplicate = () => entities.save("widget", { ...props.widget, id: "", title: t("common.copyOf", { name: props.widget.title }), place: { ...props.widget.place, y: props.widget.place.y + props.widget.place.h } }).catch(ui.fail);
const menu = computed<MenuItem[]>(() => {
  const host = entities.hostById.get(hostId.value ?? "");
  const { source } = props.widget;
  const saved = source?.type === "source" ? entities.sourceById.get(source.sourceId) : undefined;
  // Through an SSH host the address does not exist for the browser of this computer.
  const url = saved && !saved.hostId ? webUrl(saved.url) : null;
  return [
    { label: t("observe.dashboard.refresh"), icon: RefreshCw, disabled: !prepared.value.ok, run: () => ask("manual") },
    { label: t("observe.dashboard.explore"), icon: ChartLine, disabled: !sourceName(source), run: () => explore() },
    ...(url ? [{ label: t("observe.dashboard.openTool", { name: saved!.name }), icon: ExternalLink, run: () => openWeb(url) }] : []),
    ...(host
      ? [
          { separator: true },
          ...(isSsh(host) ? [{ label: t("observe.dashboard.terminalOf", { name: host.name }), icon: SquareTerminal, run: () => void openTerminal(host.id) }] : []),
          { label: t("observe.dashboard.filesOf", { name: host.name }), icon: Folder, run: () => void openFiles(host.id) },
          ...(entities.dbsByHost.get(host.id) ?? []).map((d) => ({ label: d.name, icon: Database, run: () => void openDatabase(d.id) })),
        ]
      : []),
    { separator: true },
    { label: t("common.edit"), icon: Pencil, run: edit },
    { label: t("common.duplicate"), icon: Copy, run: () => void duplicate() },
    { label: t("common.delete"), icon: Trash2, danger: true, run: () => void deleteWidget(props.widget).catch(ui.fail) },
  ];
});
const STEPS: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
function onKey(mode: "move" | "resize", e: KeyboardEvent) {
  const step = STEPS[e.key];
  if (!step || e.ctrlKey || e.metaKey || e.altKey) return;
  e.preventDefault();
  emit("nudge", mode, ...step);
}
</script>
<template>
  <article class="group/widget relative flex min-h-0 min-w-0 flex-col overflow-hidden rounded-md border bg-bg" :class="editing ? 'border-edge' : 'border-line'" :aria-label="title" :aria-busy="busy">
    <header class="flex h-8 shrink-0 items-center gap-1.5 pl-2.5 pr-1" :class="editing && movable && 'cursor-move touch-none bg-panel'" @pointerdown="editing && movable && !($event.target as HTMLElement).closest('button:not([data-grip])') && emit('grab', 'move', $event)">
      <button v-if="editing && movable" type="button" data-grip class="icon-btn -ml-1.5 size-6! cursor-move" :aria-label="t('observe.dashboard.move', { name: title })" :title="t('observe.dashboard.moveHint')" @keydown="onKey('move', $event)"><GripVertical :size="14" aria-hidden="true" /></button>
      <h2 class="min-w-0 truncate text-xs font-semibold" :title="title">{{ title }}</h2>
      <EnvBadge :env="sourceEnv(widget.source)" />
      <span class="flex-1" />
      <UiSpinner v-if="busy && loaded" :size="12" class="text-faint" />
      <UiMenu :items="menu" align="end"><IconButton class="size-6!" :icon="EllipsisVertical" :size="14" :label="t('observe.dashboard.menuOf', { name: title })" /></UiMenu>
    </header>
    <div class="min-h-0 flex-1 px-1.5 pb-1.5" :class="editing && 'pointer-events-none select-none'">
      <div v-if="!prepared.ok" class="pointer-events-auto flex h-full flex-col gap-2 overflow-auto px-1">
        <p class="text-muted">{{ problem }}</p>
        <template v-if="prepared.reason === 'review'">
          <pre class="selectable min-h-10 flex-1 overflow-auto whitespace-pre-wrap rounded-sm bg-panel px-2 py-1.5 font-mono text-xs [overflow-wrap:anywhere]" tabindex="0" :aria-label="t('observe.dashboard.query')">{{ widget.query.expression }}</pre>
          <div class="flex flex-wrap items-center gap-2"><button type="button" class="btn" :disabled="confirming" @click="accept">{{ t("observe.dashboard.runQuery") }}</button><span class="text-xs text-muted">{{ t("observe.dashboard.runsOn", { name: sourceName(widget.source) ?? "" }) }}</span></div>
        </template>
        <RefPicker v-else-if="prepared.reason === 'noSource'" class="max-w-80 shrink-0" :model-value="null" :signals="signals" :label="t('observe.dashboard.source')" :placeholder="t('observe.dashboard.sourcePlaceholder')" @update:model-value="$event && emit('source', $event)" />
        <div v-else><button type="button" class="btn" @click="edit">{{ t("common.edit") }}</button></div>
      </div>
      <div v-else-if="loaded" class="flex h-full flex-col">
        <div class="min-h-0 flex-1" :class="(error || (busy && minutes !== Math.round((loaded.range.toMs - loaded.range.fromMs) / 60000))) && 'opacity-55'">
          <WidgetView :kind="widget.kind" :result="loaded.result" :range="loaded.range" :label="title" :preset="widget.query.preset" @trace="openTrace" @error="openError" @open-trace="openTrace($event.traceId)" />
        </div>
        <p v-if="error" role="status" class="mt-1 flex shrink-0 items-center gap-1.5 rounded-sm bg-danger-soft px-1.5 py-0.5 text-xs" :title="error.message">
          <Clock :size="12" class="shrink-0 text-danger" aria-hidden="true" />
          <span class="min-w-0 flex-1 truncate">{{ t("observe.dashboard.stale", { when: age }) }} {{ t(`errors.${error.code}.title`) }}</span>
          <button type="button" class="shrink-0 rounded-sm px-1 font-medium underline" @click="ask('manual')">{{ t("common.retry") }}</button>
        </p>
      </div>
      <div v-else-if="error" role="status" class="flex h-full gap-2 overflow-auto px-1">
        <TriangleAlert :size="15" class="mt-px shrink-0 text-danger" aria-hidden="true" />
        <div class="selectable min-w-0 flex-1">
          <p class="font-semibold">{{ t(`errors.${error.code}.title`) }}</p>
          <p class="text-xs text-muted">{{ t(`errors.${error.code}.action`) }}</p>
          <p v-if="error.message" class="mt-0.5 whitespace-pre-wrap font-mono text-xs text-muted [overflow-wrap:anywhere]">{{ error.message }}</p>
          <button type="button" class="btn my-1.5" @click="ask('manual')">{{ t("common.retry") }}</button>
        </div>
      </div>
      <div v-else class="grid h-full place-items-center text-muted"><span v-if="busy" class="flex items-center gap-2"><UiSpinner />{{ t("observe.dashboard.loading") }}<button type="button" class="btn btn-quiet" @click="cancel">{{ t("common.cancel") }}</button></span><button v-else type="button" class="btn" @click="ask('manual')">{{ t("observe.dashboard.load") }}</button></div>
    </div>
    <button v-if="editing && movable" type="button" class="absolute bottom-0 right-0 grid size-6 cursor-nwse-resize touch-none place-items-center rounded-sm text-muted hover:text-text focus-visible:-outline-offset-2" :aria-label="t('observe.dashboard.resize', { name: title })" :title="t('observe.dashboard.resizeHint')" @pointerdown="emit('grab', 'resize', $event)" @keydown="onKey('resize', $event)">
      <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M9 1v8H1" fill="none" stroke="currentColor" stroke-width="2" /></svg>
    </button>
  </article>
</template>
