<script setup lang="ts">
import { Check, EllipsisVertical, FileOutput, LayoutDashboard, LayoutGrid, Pencil, Plus, RefreshCw, Settings2, Trash2 } from "@lucide/vue";
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, useTemplateRef } from "vue";
import { useI18n } from "vue-i18n";
import WidgetCard from "@/components/observe/WidgetCard.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { Dashboard } from "@/ipc/bindings/Dashboard";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { Widget } from "@/ipc/bindings/Widget";
import type { PaneSpec } from "@/lib/layout";
import { deleteDashboard, exportDashboard } from "@/lib/observe/dashboards";
import { loadCapabilities } from "@/lib/observe/explore-query";
import { periodOptions, refreshOptions } from "@/lib/observe/period-options";
import { useDocumentVisible, useRefreshClock } from "@/lib/observe/refresh";
import { arrange, movedItems, narrow, newWidget, placeItem } from "@/lib/observe/widgets";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "dashboard" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const entities = useEntities();
const ui = useUi();
const vault = useVault();
const dashboard = computed(() => entities.dashboardById.get(props.pane.dashboardId));
const saved = computed(() => entities.lists.widget.filter((w) => w.dashboardId === props.pane.dashboardId));
const change = (patch: Partial<Dashboard>) => dashboard.value && entities.save("dashboard", { ...dashboard.value, ...patch }).catch(ui.fail);

// Refresh
const documentVisible = useDocumentVisible();
const ready = ref(false);
/** The languages of the sources decide how a variable is escaped. */
void loadCapabilities().catch(ui.fail).finally(() => (ready.value = true));
const running = computed(() => props.visible && documentVisible.value && vault.ready && ready.value);
const autoTick = ref(0);
const manualTick = ref(0);
const minutes = computed(() => dashboard.value?.rangeMinutes || 60);
const secs = computed(() => dashboard.value?.refreshSecs ?? 0);
/** The core repeats an answer for five seconds, so asking more often brings nothing. */
const every = computed(() => (secs.value > 0 ? Math.max(5, secs.value) : 0));
const clock = useRefreshClock(every, running, () => autoTick.value++);
function refresh() {
  manualTick.value++;
  clock.restart();
}
const periods = periodOptions(minutes);
const intervals = refreshOptions(secs);

// Grid
const ROW = 56;
const GAP = 10;
const root = useTemplateRef<HTMLElement>("root");
const grid = useTemplateRef<HTMLElement>("grid");
const width = ref(1000);
const observer = new ResizeObserver(([entry]) => (width.value = entry.contentRect.width));
onMounted(() => observer.observe(root.value!));
const columns = computed(() => (width.value >= 700 ? 12 : width.value >= 440 ? 2 : 1));
const editing = ref(false);
const movable = computed(() => columns.value === 12);
/** Places while dragging and until they are saved. */
const preview = shallowRef<Widget[] | null>(null);
const arranged = computed(() => arrange(saved.value));
const current = computed(() => {
  if (!preview.value) return arranged.value;
  const places = new Map(preview.value.map((w) => [w.id, w.place]));
  return arrange(arranged.value.map((w) => ({ ...w, place: places.get(w.id) ?? w.place })));
});
const shown = computed(() => {
  const list = columns.value === 12 ? current.value : narrow(current.value, columns.value === 2 ? 2 : 1);
  // Reordering the elements would take the focus away from the one being moved with the keyboard.
  return editing.value ? [...list].sort((a, b) => (a.id < b.id ? -1 : 1)) : list;
});
const spoken = ref("");

let writing = Promise.resolve();
function commit(next: Widget[]) {
  preview.value = next;
  writing = writing.then(async () => {
    if (preview.value !== next) return;
    try {
      await Promise.all(movedItems(saved.value, next).map((w) => entities.save("widget", { ...(saved.value.find((x) => x.id === w.id) ?? w), place: w.place })));
    } catch (e) {
      ui.fail(e);
    }
    if (preview.value === next) preview.value = null;
  });
}
const moved = (base: Widget, mode: "move" | "resize", x: number, y: number) => (mode === "move" ? { ...base.place, x: base.place.x + x, y: base.place.y + y } : { ...base.place, w: base.place.w + x, h: base.place.h + y });
let release: (() => void) | undefined;
function grab(id: string, mode: "move" | "resize", down: PointerEvent) {
  const start = current.value;
  const item = start.find((w) => w.id === id);
  if (down.button !== 0 || !item || !grid.value) return;
  down.preventDefault();
  release?.();
  const step = (grid.value.clientWidth + GAP) / 12;
  const scrolled = root.value!.scrollTop;
  let last = "";
  const move = (e: PointerEvent) => {
    const x = Math.round((e.clientX - down.clientX) / step);
    const y = Math.round((e.clientY - down.clientY + root.value!.scrollTop - scrolled) / (ROW + GAP));
    if (`${x},${y}` === last) return;
    last = `${x},${y}`;
    preview.value = placeItem(start, id, moved(item, mode, x, y));
  };
  const stop = (keep: boolean) => {
    release?.();
    if (keep && preview.value) commit(preview.value);
    else preview.value = null;
  };
  const up = () => stop(true);
  const lost = () => stop(false);
  const key = (e: KeyboardEvent) => {
    if (e.key !== "Escape") return;
    e.stopPropagation();
    stop(false);
  };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
  window.addEventListener("pointercancel", lost);
  window.addEventListener("keydown", key, true);
  release = () => {
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
    window.removeEventListener("pointercancel", lost);
    window.removeEventListener("keydown", key, true);
    release = undefined;
  };
}
const placeText = (list: Widget[]) => JSON.stringify(list.map((w) => [w.id, w.place]).sort());
function nudge(id: string, mode: "move" | "resize", x: number, y: number) {
  const start = current.value;
  const item = start.find((w) => w.id === id);
  if (!item) return;
  // Without empty rows, going down only shows once it passes the next widget.
  const before = placeText(start);
  for (let n = 1; n <= (mode === "move" && y ? 40 : 1); n++) {
    const next = placeItem(start, id, moved(item, mode, x * n, y * n));
    if (placeText(next) === before) continue;
    const { place } = next.find((w) => w.id === id)!;
    spoken.value = t("observe.dashboard.placed", { name: item.title, column: place.x + 1, row: place.y + 1, w: place.w, h: place.h });
    return commit(next);
  }
}

/** The other widgets that came from the same source get it too. */
async function chooseSource(widget: Widget, source: SourceRef) {
  const same = saved.value.filter((w) => w.id === widget.id || (widget.sourceHint && !w.source && w.sourceHint === widget.sourceHint));
  try {
    for (const w of same) await entities.save("widget", { ...w, source });
    if (same.length > 1) ui.ok(t("observe.dashboard.sourceApplied", { n: same.length }, same.length));
  } catch (e) {
    ui.fail(e);
  }
}
const add = () => ui.open("observeWidget", { value: newWidget(props.pane.dashboardId), minutes: minutes.value });
const menu = computed<MenuItem[]>(() => [
  { label: t("observe.dashboard.settings"), icon: Settings2, run: () => ui.open("dashboardEdit", { value: dashboard.value! }) },
  { label: t("observe.dashboard.export"), icon: FileOutput, run: () => void exportDashboard(dashboard.value!).catch(ui.fail) },
  { label: t("observe.dashboard.all"), icon: LayoutDashboard, run: () => useTabs().openSingleton("dashboards") },
  { separator: true },
  { label: t("common.delete"), icon: Trash2, danger: true, run: () => void deleteDashboard(dashboard.value!).catch(ui.fail) },
]);
const setVariable = (name: string, value: string) => change({ variables: dashboard.value!.variables.map((v) => (v.name === name ? { ...v, value: value.trim() } : v)) });

const unregister = useTabs().register(props.leafId, { focus: () => root.value?.focus({ preventScroll: true }) });
onBeforeUnmount(() => {
  unregister();
  release?.();
  observer.disconnect();
});
</script>
<template>
  <div class="@container flex h-full flex-col">
    <UiEmpty v-if="!dashboard && entities.loaded" :icon="LayoutDashboard" :title="t('observe.dashboard.missing')" :body="t('observe.dashboard.missingBody')" />
    <template v-if="dashboard">
      <h1 class="sr-only">{{ dashboard.name }}</h1>
      <div class="flex shrink-0 flex-wrap items-center gap-x-2 gap-y-1.5 border-b border-line px-3 py-1.5" role="toolbar" :aria-label="t('observe.dashboard.controls')">
        <UiSelect class="w-auto! min-w-36" :model-value="String(minutes)" :options="periods" :label="t('observe.dashboard.period')" @update:model-value="change({ rangeMinutes: Number($event) })" />
        <UiSelect class="w-auto! min-w-36" :model-value="String(secs)" :options="intervals" :label="t('observe.dashboard.refreshEvery')" @update:model-value="change({ refreshSecs: Number($event) })" />
        <IconButton :icon="RefreshCw" :label="t('observe.dashboard.refresh')" @click="refresh" />
        <label v-for="v in dashboard.variables" :key="v.name" class="flex min-w-0 items-center gap-1.5">
          <span class="text-xs text-muted">{{ v.name }}</span>
          <input type="text" class="field w-36!" :value="v.value" :list="`var-${leafId}-${v.name}`" spellcheck="false" autocomplete="off" @change="setVariable(v.name, ($event.target as HTMLInputElement).value)" />
          <datalist :id="`var-${leafId}-${v.name}`"><option v-for="c in v.choices" :key="c" :value="c" /></datalist>
        </label>
        <div class="ml-auto flex items-center gap-2">
          <button type="button" class="btn" @click="add"><Plus :size="14" aria-hidden="true" />{{ t("observe.dashboard.addWidget") }}</button>
          <button v-if="saved.length" type="button" class="btn" :class="editing && 'btn-primary'" :aria-pressed="editing" @click="editing = !editing"><component :is="editing ? Check : LayoutGrid" :size="14" aria-hidden="true" />{{ t(editing ? "observe.dashboard.done" : "observe.dashboard.arrange") }}</button>
          <UiMenu :items="menu" align="end"><IconButton :icon="EllipsisVertical" :label="t('observe.dashboard.more')" /></UiMenu>
        </div>
      </div>
      <p v-if="editing" class="shrink-0 border-b border-line bg-panel px-3 py-1 text-xs text-muted">{{ t(movable ? "observe.dashboard.arrangeHint" : "observe.dashboard.arrangeNarrow") }}</p>
    </template>
    <div ref="root" class="min-h-0 flex-1 overflow-y-auto p-3 outline-none" tabindex="-1">
      <UiEmpty v-if="dashboard && !saved.length" :icon="Pencil" :title="t('observe.dashboard.emptyTitle')" :body="t('observe.dashboard.emptyBody')">
        <button type="button" class="btn btn-primary" @click="add"><Plus :size="14" aria-hidden="true" />{{ t("observe.dashboard.addWidget") }}</button>
      </UiEmpty>
      <div v-else-if="dashboard" ref="grid" class="grid grid-cols-[repeat(12,minmax(0,1fr))]" :style="{ gridAutoRows: `${ROW}px`, gap: `${GAP}px` }">
        <WidgetCard
          v-for="w in shown"
          :key="w.id"
          :widget="w"
          :variables="dashboard.variables"
          :minutes="minutes"
          :active="running"
          :auto-tick="autoTick"
          :manual-tick="manualTick"
          :editing="editing"
          :movable="movable"
          :style="{ gridColumn: `${w.place.x + 1} / span ${w.place.w}`, gridRow: `${w.place.y + 1} / span ${w.place.h}` }"
          @grab="(mode, e) => grab(w.id, mode, e)"
          @nudge="(mode, x, y) => nudge(w.id, mode, x, y)"
          @source="chooseSource(w, $event)"
        />
      </div>
      <p class="sr-only" aria-live="polite">{{ spoken }}</p>
    </div>
  </div>
</template>
