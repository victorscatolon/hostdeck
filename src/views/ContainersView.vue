<script setup lang="ts">
import { BrushCleaning, Container, Unplug } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import CleanDialog from "@/components/containers/CleanDialog.vue";
import ContainerDetail, { type DetailTab } from "@/components/containers/ContainerDetail.vue";
import ContainerList from "@/components/containers/ContainerList.vue";
import EngineState from "@/components/containers/EngineState.vue";
import FailureList from "@/components/containers/FailureList.vue";
import ResourceList from "@/components/containers/ResourceList.vue";
import type { SelectOption } from "@/components/ui/types";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSearch from "@/components/ui/UiSearch.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import ViewPage from "@/components/ViewPage.vue";
import type { ContainerItem } from "@/ipc/bindings/ContainerItem";
import type { ContainerResourceKind } from "@/ipc/bindings/ContainerResourceKind";
import { actOn, confirmRemoval, openContainerTerminal, removeResources } from "@/lib/containers/actions";
import { sourceKey } from "@/lib/containers/engine";
import { placeName, sourceEnv, sourceName } from "@/lib/containers/labels";
import { groupContainers, type ActionType } from "@/lib/containers/list";
import { filterRows, removable, resourceRows, type ResourceRow } from "@/lib/containers/resources";
import { useResources } from "@/lib/containers/use-resources";
import { useWatch } from "@/lib/containers/use-watch";
import { useDocumentVisible } from "@/lib/observe/refresh";
import { useContainers, type ContainerFailure } from "@/stores/containers";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";

const props = defineProps<{ leafId: string; visible: boolean; active: boolean }>();
const { t } = useI18n();
const store = useContainers();
const tabs = useTabs();
const ui = useUi();
const vault = useVault();
const windowVisible = useDocumentVisible();
const shown = computed(() => props.visible && windowVisible.value && vault.ready);
const source = computed(() => store.current);
const key = computed(() => source.value && sourceKey(source.value));

type View = "containers" | ContainerResourceKind;
const view = ref<View>("containers");
const views = computed(() => (["containers", "image", "volume", "network"] as const).map((id) => ({ id, label: t(`containers.view.${id}`) })));

const { phase, error, items, stats, retrying, open } = useWatch(() => source.value, () => shown.value, () => resources.changed());
/** Answering now: what is on screen can be acted on. */
const live = computed(() => phase.value === "live");
const resources = useResources(() => source.value, () => live.value && view.value !== "containers");
// A container that appears or goes away changes what is in use.
watch(() => items.value?.map((c) => c.id).sort().join(), resources.changed);

const state = computed(() => {
  if (!store.info) return live.value ? "ready" : "gone";
  return error.value?.code === "permissionDenied" && !items.value ? "denied" : store.info.state;
});
/** The list, even an old one while the connection comes back. */
const usable = computed(() => live.value || (state.value === "ready" && items.value !== null));
const looking = ref(false);
async function look() {
  looking.value = true;
  await store.refresh(true).catch(ui.fail);
  looking.value = false;
  if (store.info?.state === "ready" && phase.value === "lost") open();
}

const options = computed(() => {
  const list = store.engines.map((e): SelectOption => {
    const name = sourceName(e.source);
    const said = e.state === "asleep" && e.source.place.type === "host" ? "asleepHost" : e.state;
    return { value: sourceKey(e.source), label: e.state === "ready" ? name : `${name} (${t(`containers.engineState.${said}`)})` };
  });
  // The one on screen stays in the list, even if it is not there any more.
  if (source.value && !store.info) list.push({ value: sourceKey(source.value), label: `${sourceName(source.value)} (${t("containers.engineState.gone")})` });
  return list;
});
function choose(value: string) {
  const found = store.engines.find((e) => sourceKey(e.source) === value);
  if (found) store.select(found.source);
}

const search = ref("");
const onlyRunning = ref(false);
const groups = computed(() => groupContainers(items.value ?? [], search.value, onlyRunning.value));
const rows = computed(() => (resources.all.value && view.value !== "containers" ? resourceRows(resources.all.value, view.value) : []));
const foundRows = computed(() => filterRows(rows.value, search.value));
watch(view, () => (search.value = ""));

const failures = shallowRef<ContainerFailure[]>([]);
async function act(targets: ContainerItem[], type: ActionType, project: string | null) {
  if (!source.value) return;
  failures.value = [];
  const own = key.value;
  try {
    const failed = await actOn(source.value, targets, type, project);
    if (failed && own === key.value) failures.value = failed;
  } catch (e) {
    ui.fail(e);
  }
}
const removing = ref(new Set<string>());
/** `asked`: the user has already seen exactly what goes. */
async function remove(kind: ContainerResourceKind, targets: ResourceRow[], asked = false) {
  const engine = source.value;
  if (!engine || (!asked && !(await confirmRemoval(engine, kind, targets)))) return;
  failures.value = [];
  const own = sourceKey(engine);
  const ids = targets.map((r) => r.id);
  try {
    for (const id of ids) removing.value.add(id);
    const failed = await removeResources(engine, kind, targets);
    if (own !== key.value) return;
    failures.value = failed;
    await resources.load();
  } catch (e) {
    ui.fail(e);
  } finally {
    for (const id of ids) removing.value.delete(id);
  }
}
const cleaning = shallowRef<{ kind: ContainerResourceKind; rows: ResourceRow[] } | null>(null);
const clean = () => view.value !== "containers" && (cleaning.value = { kind: view.value, rows: rows.value.filter(removable) });

/** Container with the details open; the last one known, for when it is removed. */
const picked = shallowRef<ContainerItem | null>(null);
const tab = ref<DetailTab>("logs");
const present = computed(() => items.value?.find((c) => c.id === picked.value?.id) ?? null);
watch(present, (now) => now && (picked.value = now));
const list = ref<InstanceType<typeof ContainerList> | null>(null);
const detail = ref<InstanceType<typeof ContainerDetail> | null>(null);
const panel = ref<HTMLElement | null>(null);
function show(item: ContainerItem, part: DetailTab) {
  picked.value = item;
  tab.value = part;
}
/** Esc in a search only clears it. */
const onEscape = (e: KeyboardEvent) => !(e.target as Element).closest("input") && void closeDetail();
async function closeDetail() {
  const id = picked.value?.id ?? null;
  const inside = panel.value?.contains(document.activeElement);
  picked.value = null;
  await nextTick();
  if (inside) list.value?.focus(id);
}
watch(key, () => {
  picked.value = null;
  failures.value = [];
  cleaning.value = null;
}, { flush: "sync" });

/** Beside the list when there is room; below it otherwise, where the lines of the logs still fit. */
const area = ref<HTMLElement | null>(null);
const wide = ref(true);
const observer = new ResizeObserver(([e]) => (wide.value = e.contentRect.width >= 1180));
watch(area, (el, old) => {
  if (old) observer.unobserve(old);
  if (el) observer.observe(el);
});
const SIZE = "ui.containerDetail";
const share = ref(Math.min(80, Math.max(20, Number(localStorage.getItem(SIZE)) || 50)));
function resize(to: number) {
  share.value = Math.min(80, Math.max(20, to));
  localStorage.setItem(SIZE, String(Math.round(share.value)));
}
function drag(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement;
  const box = area.value?.getBoundingClientRect();
  if (!box) return;
  el.setPointerCapture(e.pointerId);
  const move = (m: PointerEvent) => resize(wide.value ? ((box.right - m.clientX) / box.width) * 100 : ((box.bottom - m.clientY) / box.height) * 100);
  el.addEventListener("pointermove", move);
  el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
}
function nudge(e: KeyboardEvent) {
  const by = { ArrowLeft: 4, ArrowUp: 4, ArrowRight: -4, ArrowDown: -4 }[e.key];
  if (!by) return;
  e.preventDefault();
  resize(share.value + by);
}

const input = ref<InstanceType<typeof UiSearch> | null>(null);
const off = tabs.register(props.leafId, {
  focus: () => input.value?.focus(),
  find: () => (picked.value && tab.value === "logs" && panel.value?.contains(document.activeElement) ? detail.value?.find() : input.value?.select()),
});
onBeforeUnmount(() => {
  off();
  observer.disconnect();
});
</script>
<template>
  <ViewPage :title="t('nav.containers')" flush :empty="!source">
    <template #empty>
      <p v-if="!store.loaded" class="flex items-center gap-2 p-5 text-muted" role="status"><UiSpinner />{{ t("common.loading") }}</p>
      <UiEmpty v-else fill :icon="Container" :title="t('containers.none')" :body="t('containers.noneBody')">
        <button type="button" class="btn" :disabled="looking" @click="look"><UiSpinner v-if="looking" />{{ t("containers.lookAgain") }}</button>
      </UiEmpty>
    </template>
    <template #start>
      <UiSelect class="max-w-full" :class="usable ? 'w-60!' : 'w-80!'" :model-value="key ?? ''" :options="options" :label="t('containers.engine')" @update:model-value="choose" />
      <template v-if="usable">
        <SegmentedTabs v-model="view" :items="views" :label="t('containers.views')" />
        <UiSearch ref="input" v-model="search" :label="view === 'containers' ? t('containers.search') : t('containers.searchResources', { name: t(`containers.view.${view}`).toLowerCase() })" />
      </template>
    </template>
    <template v-if="usable" #actions>
      <button v-if="view === 'containers'" type="button" class="btn" :class="onlyRunning && 'border-accent! bg-accent-soft!'" :aria-pressed="onlyRunning" @click="onlyRunning = !onlyRunning">{{ t("containers.onlyRunning") }}</button>
      <button v-else type="button" class="btn" :disabled="!live || !resources.all.value" @click="clean"><BrushCleaning :size="14" aria-hidden="true" />{{ t("containers.clean") }}</button>
    </template>

    <div v-if="source && usable" class="flex min-h-0 flex-1 flex-col">
      <div v-if="!live" role="status" class="flex shrink-0 items-center gap-2 border-b border-line bg-panel px-4 py-1.5">
        <UiSpinner v-if="phase === 'opening'" /><Unplug v-else :size="14" class="text-danger" aria-hidden="true" />
        <span class="min-w-0 flex-1">{{ t("containers.lost") }}</span>
        <span v-if="retrying || phase === 'opening'" class="text-xs text-muted">{{ t("containers.retrying") }}</span>
        <button type="button" class="btn h-6! text-xs" :disabled="phase === 'opening'" @click="open">{{ t("common.retry") }}</button>
      </div>
      <FailureList v-if="failures.length" :failures="failures" @close="failures = []" />
      <div v-show="view === 'containers'" ref="area" class="flex min-h-0 flex-1" :class="wide ? 'flex-row' : 'flex-col'">
        <div class="min-h-0 min-w-0 flex-1">
          <UiEmpty v-if="!items?.length" fill :icon="Container" :title="t('containers.empty')" :body="t('containers.emptyBody', { name: sourceName(source) })" />
          <UiEmpty v-else-if="!groups.length" small :title="t(search.trim() ? 'containers.noMatch' : 'containers.noneRunning')"><button type="button" class="btn" @click="(search = ''), (onlyRunning = false)">{{ t("containers.showAll") }}</button></UiEmpty>
          <ContainerList v-else ref="list" :source="source" :groups="groups" :stats="stats" :selected="picked?.id ?? null" :disabled="!live" @open="show" @act="act" @terminal="openContainerTerminal(source!, $event)" />
        </div>
        <template v-if="picked">
          <div role="separator" tabindex="0" :aria-label="t('containers.detail.resize')" :aria-orientation="wide ? 'vertical' : 'horizontal'" :aria-valuenow="Math.round(share)" aria-valuemin="20" aria-valuemax="80" class="z-20 shrink-0 bg-line bg-clip-content hover:bg-accent focus-visible:bg-accent" :class="wide ? '-mx-[3px] w-[7px] cursor-col-resize px-[3px]' : '-my-[3px] h-[7px] cursor-row-resize py-[3px]'" @pointerdown.prevent="drag" @keydown="nudge" />
          <div ref="panel" class="min-h-0 min-w-0 shrink-0" :style="{ flexBasis: `${share}%` }" @keydown.esc="onEscape">
            <ContainerDetail ref="detail" :key="picked.id" v-model:tab="tab" :source="source" :item="picked" :gone="live && !present" :active="shown && live && view === 'containers'" @close="closeDetail" @terminal="openContainerTerminal(source!, picked!)" />
          </div>
        </template>
      </div>
      <div v-if="view !== 'containers'" class="min-h-0 flex-1">
        <UiError v-if="resources.error.value && live" class="m-4" :error="resources.error.value" inline @retry="resources.load" />
        <p v-else-if="!resources.all.value" class="flex items-center gap-2 p-5 text-muted" role="status"><UiSpinner />{{ t("common.loading") }}</p>
        <UiEmpty v-else-if="!rows.length" fill :icon="Container" :title="t(`containers.resource.${view}.empty`)" :body="t(`containers.resource.${view}.emptyBody`, { name: sourceName(source) })" />
        <UiEmpty v-else-if="!foundRows.length" small :title="t('containers.noMatch')" />
        <ResourceList v-else :key="view" :kind="view" :rows="foundRows" :removing="removing" :disabled="!live" @remove="remove(view as ContainerResourceKind, $event)" />
      </div>
    </div>
    <div v-else-if="source" class="min-h-0 flex-1">
      <EngineState v-if="state !== 'ready'" :source="source" :state="state" :opening="phase === 'opening'" :looking="looking" :error="state === 'asleep' ? error : null" @open="open" @look="look" />
      <UiError v-else-if="phase === 'lost' && error && !retrying" :error="error" @retry="open" />
      <p v-else class="flex items-center gap-2 p-5 text-muted" role="status"><UiSpinner />{{ t("containers.loading") }}</p>
    </div>
    <CleanDialog v-if="cleaning" v-bind="cleaning" :production="source && sourceEnv(source) === 'production' ? placeName(source) : null" @close="cleaning = null" @remove="remove(cleaning.kind, $event, true)" />
  </ViewPage>
</template>
