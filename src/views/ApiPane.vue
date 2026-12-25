<script setup lang="ts">
import { Braces, ChevronDown, Columns2, Cookie, PanelLeft, Plus, Rows2, X } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowReactive, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import CloseDialog from "@/components/api/request/CloseDialog.vue";
import ConflictDialog from "@/components/api/request/ConflictDialog.vue";
import CookiesDialog from "@/components/api/request/CookiesDialog.vue";
import RequestView from "@/components/api/request/RequestView.vue";
import SaveDialog from "@/components/api/request/SaveDialog.vue";
import VariablesDialog from "@/components/api/request/VariablesDialog.vue";
import HistoryPanel from "@/components/api/tree/HistoryPanel.vue";
import TreePanel from "@/components/api/tree/TreePanel.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import type { ApiExample } from "@/ipc/bindings/ApiExample";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { ApiRequestKind } from "@/ipc/bindings/ApiRequestKind";
import { apiHistoryGet } from "@/ipc/commands";
import { withoutTyped } from "@/lib/api/equal";
import { failApi } from "@/lib/api/errors";
import { methodClass, methodLabel } from "@/lib/api/method";
import { keepPane, takePane } from "@/lib/api/pane-memory";
import { RequestTab } from "@/lib/api/request-tab";
import { exampleResult } from "@/lib/api/response";
import type { OpenRequest, PaneSpec } from "@/lib/layout";
import { useApi } from "@/stores/api";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "api" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const api = useApi();
const entities = useEntities();
const tabs = useTabs();
const ui = useUi();
const vault = useVault();
const id = props.pane.collectionId;
const collection = computed(() => api.collectionById.get(id));

// Tabs
const start = takePane(props.leafId) ?? props.pane;
const requests = shallowReactive<RequestTab[]>([]);
const activeKey = ref(0);
const current = computed(() => requests.find((x) => x.key === activeKey.value));
/** Mounted on the first time each one is shown: a workspace may come with many. */
const visited = shallowReactive(new Set<number>());
watch(activeKey, (key) => visited.add(key), { flush: "sync" });
const views = new Map<number, InstanceType<typeof RequestView>>();
const setView = (key: number, el: unknown) => (el ? views.set(key, el as InstanceType<typeof RequestView>) : views.delete(key));
const strip = ref<HTMLElement | null>(null);

async function reveal() {
  await nextTick();
  strip.value?.querySelector('[aria-selected="true"]')?.parentElement?.scrollIntoView({ block: "nearest", inline: "nearest" });
}
async function select(tab: RequestTab, focus = false) {
  activeKey.value = tab.key;
  if (narrow.value) sideOpen.value = false;
  await reveal();
  if (focus) views.get(tab.key)?.focus();
}
function add(tab: RequestTab, draft?: ApiRequest) {
  // A tab just opened and not used gives its place.
  const used = current.value?.blank ? requests.indexOf(current.value) : -1;
  if (used >= 0) requests.splice(used, 1, tab)[0].dispose();
  else requests.splice(current.value ? requests.indexOf(current.value) + 1 : requests.length, 0, tab);
  if (tab.state.requestId) void tab.load(draft);
  return tab;
}
function openRequest(requestId: string | null, draft?: ApiRequest) {
  const known = requestId ? requests.find((x) => x.state.requestId === requestId) : undefined;
  const tab = known ?? add(new RequestTab(id, requestId, draft));
  void select(tab, !requestId);
  return tab;
}
function create(kind: ApiRequestKind = "http", folderId: string | null = null) {
  const tab = add(new RequestTab(id, null));
  tab.state.request.folderId = folderId;
  tab.state.request.kind = kind;
  if (kind !== "http") tab.state.section = kind === "grpc" ? "service" : "message";
  void select(tab, true);
}
async function openExample(example: ApiExample) {
  const tab = openRequest(example.requestId);
  if (tab.sending.state.running) await tab.sending.cancel().catch(() => undefined);
  tab.sending.show(exampleResult(example));
  tab.state.example = example;
}
async function openHistory(historyId: string) {
  try {
    const { item, request, result } = await apiHistoryGet(historyId);
    const saved = item.requestId && api.requestMeta(id, item.requestId);
    const tab = openRequest(null, { ...request, id: "", name: request.name || item.name, folderId: saved ? saved.folderId : null });
    tab.sending.show(result);
  } catch (e) {
    failApi(e);
  }
}
function drop(tab: RequestTab) {
  const at = requests.indexOf(tab);
  if (at < 0) return;
  requests.splice(at, 1);
  visited.delete(tab.key);
  tab.dispose();
  if (activeKey.value === tab.key && requests.length) void select(requests[Math.min(at, requests.length - 1)]);
}
async function close(tab: RequestTab) {
  if (tab.dirty.value && !(await settle(tab))) return;
  drop(tab);
}
/** Deleted here: what was not saved in them stays, as a new request. */
function onRemoved(ids: string[]) {
  for (const tab of [...requests]) {
    if (!tab.state.requestId || !ids.includes(tab.state.requestId)) continue;
    if (tab.dirty.value) void tab.refresh();
    else drop(tab);
  }
}
// The name arrives after the tab.
watch(() => current.value?.title, () => void reveal());
watch(() => api.changes, () => requests.forEach((x) => void x.refresh()));

// Saving and closing
type Dialog = { type: "save"; tab: RequestTab; closing: boolean; done: (ok: boolean) => void } | { type: "close"; tab: RequestTab; done: (choice: "save" | "discard" | null) => void } | { type: "conflict"; tab: RequestTab } | { type: "cookies" | "variables" };
const dialog = shallowRef<Dialog | null>(null);
const nameOf = (tab: RequestTab) => tab.title || t("api.pane.request.untitled");
async function write(tab: RequestTab, overwrite = false): Promise<boolean> {
  try {
    if (await tab.save(overwrite)) {
      dialog.value = null;
      await api.loadTree(id);
      return true;
    }
    dialog.value = { type: "conflict", tab };
  } catch (e) {
    failApi(e);
  }
  return false;
}
function save(tab: RequestTab, closing = false): Promise<boolean> {
  if (tab.state.conflict) {
    dialog.value = { type: "conflict", tab };
    return Promise.resolve(false);
  }
  if (tab.state.requestId) return tab.dirty.value ? write(tab) : Promise.resolve(true);
  return new Promise((done) => (dialog.value = { type: "save", tab, closing, done }));
}
async function onSaveDialog(name: string, folderId: string | null) {
  const d = dialog.value;
  if (d?.type !== "save") return;
  Object.assign(d.tab.state.request, { name, folderId });
  const ok = await write(d.tab);
  if (ok) d.done(true);
}
function onSaveClosed(ok: boolean) {
  const d = dialog.value;
  dialog.value = null;
  if (d?.type === "save") d.done(ok);
}
/** Asks what to do with the edits. `false` stays. */
async function settle(tab: RequestTab): Promise<boolean> {
  if (!tab.state.requestId) return save(tab, true);
  const choice = await new Promise<"save" | "discard" | null>((done) => (dialog.value = { type: "close", tab, done }));
  dialog.value = null;
  if (choice === "save") return save(tab);
  if (choice === "discard") await tab.discard();
  return choice === "discard";
}
async function takeOther(tab: RequestTab) {
  await tab.takeOther();
  dialog.value = null;
}

// Environment and host
const environment = computed(() => api.activeEnvironment(id));
const environments = computed<MenuItem[]>(() => [
  { label: t("api.pane.environment.none"), checked: !environment.value, run: () => void api.selectEnvironment(id, null).catch(ui.fail) },
  ...api.environmentsOf(id).map((e) => ({ label: e.environment === "production" ? `${e.name} (${t("env.production")})` : e.name, checked: e.id === environment.value?.id, run: () => void api.selectEnvironment(id, e.id).catch(ui.fail) })),
  { separator: true },
  { label: t("api.pane.environment.manage"), run: () => manage() },
]);
const manage = () => ui.open("apiEnvironments", { collectionId: id, ...(environment.value && { environmentId: environment.value.id }) });
const host = computed(() => api.hostOf(id));
const hosts = computed<MenuItem[]>(() => [
  { label: t("api.pane.host.local"), checked: !host.value, run: () => api.selectHost(id, "") },
  ...entities.lists.host.map((h) => ({ label: h.id === collection.value?.hostId ? t("api.pane.host.default", { name: h.name }) : h.name, checked: h.id === host.value?.id, run: () => api.selectHost(id, h.id) })),
]);
const variables = computed(() => api.variablesFor(id, current.value?.state.request.folderId ?? null));

// Layout
type Side = "requests" | "history";
const side = ref<Side>("requests");
const sideWidth = ref(248);
const width = ref(1000);
const box = ref<HTMLElement | null>(null);
/** Below this, the tree opens over the request, as a menu. */
const narrow = computed(() => width.value < 640);
const sideOpen = ref(true);
watch(narrow, (on) => (sideOpen.value = !on));
const beside = ref(localStorage.getItem("api.beside") === "1");
watch(beside, (on) => localStorage.setItem("api.beside", on ? "1" : "0"));
const roomBeside = computed(() => width.value - (sideOpen.value && !narrow.value ? sideWidth.value : 0) >= 620);
let observer: ResizeObserver | undefined;
watch(box, (el) => {
  observer?.disconnect();
  if (!el || typeof ResizeObserver === "undefined") return;
  // Behind another tab the size is 0: keep the last one.
  observer = new ResizeObserver(([e]) => e.contentRect.width && (width.value = e.contentRect.width));
  observer.observe(el);
});
function resize(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement;
  const from = e.clientX - sideWidth.value;
  el.setPointerCapture(e.pointerId);
  const move = (m: PointerEvent) => (sideWidth.value = Math.min(480, Math.max(180, m.clientX - from)));
  el.addEventListener("pointermove", move);
  el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
}
function onStripKey(e: KeyboardEvent) {
  const at = requests.findIndex((x) => x.key === activeKey.value);
  const n = requests.length;
  if (!n) return;
  if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
    void select(requests[(at + (e.key === "ArrowRight" ? 1 : -1) + n) % n]).then(() => strip.value?.querySelector<HTMLElement>('[aria-selected="true"]')?.focus());
  } else if (e.key === "Delete") void close(requests[at]);
  else return;
  e.preventDefault();
}
const historyStamp = ref(0);

// Pane
const state = (drafts: (tab: RequestTab) => boolean) => ({
  open: requests.flatMap((x): OpenRequest[] => {
    const { requestId, request } = x.state;
    if (requestId) return [{ requestId, ...(drafts(x) && { draft: JSON.parse(JSON.stringify(request)) as ApiRequest }) }];
    return x.dirty.value ? [{ requestId, draft: withoutTyped(JSON.parse(JSON.stringify(request)) as ApiRequest) }] : [];
  }),
  active: Math.max(0, requests.filter((x) => x.state.requestId || x.dirty.value).findIndex((x) => x.key === activeKey.value)),
});
const off = tabs.register(props.leafId, {
  focus: () => views.get(activeKey.value)?.focus(),
  find: () => views.get(activeKey.value)?.find(),
  snapshot: () => ({ kind: "api", collectionId: id, ...state(() => false) }),
  openRequest: (requestId, draft) => void openRequest(requestId, draft),
  canClose: async () => {
    // The edits of saved requests stay in the core and come back with them.
    await Promise.all(requests.map((x) => x.flush()));
    for (const tab of [...requests]) {
      if (tab.state.requestId || !tab.dirty.value) continue;
      void select(tab);
      if (!(await save(tab, true))) return false;
    }
    return true;
  },
});
for (const { requestId, draft } of start.open) requests.push(new RequestTab(id, requestId, draft));
start.open.forEach(({ requestId, draft }, i) => requestId && void requests[i].load(draft));
if (requests.length) activeKey.value = requests[Math.min(start.active, requests.length - 1)].key;
onMounted(() => void api.ensureTree(id).catch(() => undefined));
onBeforeUnmount(() => {
  off();
  observer?.disconnect();
  // Taken down by the lock, when the core no longer answers.
  if (!vault.ready) keepPane(props.leafId, state((x) => x.pending));
  requests.forEach((x) => x.dispose());
});
</script>
<template>
  <UiEmpty v-if="api.loaded && !collection" :title="t('api.pane.missing')" :body="t('api.pane.missingBody')" />
  <div v-else-if="collection" ref="box" class="relative flex h-full">
    <Teleport defer :to="`#pane-tools-${leafId}`">
      <UiMenu :items="environments" align="end"><button type="button" class="btn btn-quiet h-6! max-w-44 px-1.5! text-xs" :title="t('api.pane.environment.label')" :aria-label="`${t('api.pane.environment.label')}: ${environment?.name ?? t('api.pane.environment.none')}`"><span class="truncate" :class="!environment && 'text-muted'">{{ environment?.name ?? t("api.pane.environment.none") }}</span><ChevronDown :size="12" class="shrink-0 text-muted" aria-hidden="true" /></button></UiMenu>
      <UiMenu :items="hosts" align="end"><button type="button" class="btn btn-quiet h-6! max-w-44 px-1.5! text-xs" :title="t('api.pane.host.hint')" :aria-label="t('api.pane.host.label')"><span class="truncate" :class="!host && 'text-muted'">{{ host ? t("api.pane.host.via", { name: host.name }) : t("api.pane.host.direct") }}</span><ChevronDown :size="12" class="shrink-0 text-muted" aria-hidden="true" /></button></UiMenu>
      <IconButton :icon="Braces" :size="14" :label="t('api.pane.variable.title')" @click="dialog = { type: 'variables' }" />
      <IconButton :icon="Cookie" :size="14" :label="t('api.pane.cookies.title')" @click="dialog = { type: 'cookies' }" />
    </Teleport>
    <div v-if="narrow && sideOpen" class="absolute inset-0 z-20 bg-black/30" @click="sideOpen = false" />
    <aside v-show="sideOpen" class="flex max-w-[85%] shrink-0 flex-col border-r border-line bg-panel" :class="narrow ? 'absolute inset-y-0 left-0 z-20 shadow-pop' : 'relative'" :style="{ width: `${sideWidth}px` }" :aria-label="t('api.pane.tree.label')" @keydown.esc="narrow && (sideOpen = false)">
      <div role="tablist" class="flex h-[34px] shrink-0 items-center gap-0.5 border-b border-line px-1.5">
        <button v-for="s in (['requests', 'history'] as const)" :key="s" type="button" role="tab" :aria-selected="side === s" class="h-6 min-w-0 truncate rounded-sm px-2 text-xs text-muted hover:bg-hover aria-selected:bg-accent-soft aria-selected:font-semibold aria-selected:text-text" @click="side = s">{{ t(`api.pane.side.${s}`) }}</button>
      </div>
      <div class="min-h-0 flex-1">
        <TreePanel v-show="side === 'requests'" :collection-id="id" :current="current?.state.requestId ?? null" @open="openRequest" @create="create" @example="openExample" @removed="onRemoved" />
        <HistoryPanel v-if="side === 'history'" :collection-id="id" :stamp="historyStamp" @open="openHistory" />
      </div>
      <div class="absolute inset-y-0 -right-[3px] z-10 w-[6px] cursor-col-resize hover:bg-accent/40" @pointerdown.prevent="resize" />
    </aside>
    <div class="flex min-w-0 flex-1 flex-col">
      <div class="flex h-[30px] shrink-0 items-stretch border-b border-line bg-panel">
        <IconButton class="mx-0.5 self-center" :icon="PanelLeft" :size="14" :label="t('api.pane.layout.side')" :aria-expanded="sideOpen" @click="sideOpen = !sideOpen" />
        <div ref="strip" role="tablist" :aria-label="t('api.pane.request.tabs')" class="flex min-w-0 overflow-x-auto [scrollbar-width:none]" @keydown="onStripKey">
          <div v-for="x in requests" :key="x.key" class="group flex shrink-0 items-center border-r border-line pr-1" :class="x.key === activeKey ? 'bg-bg shadow-[inset_0_2px_0_var(--accent)]' : 'text-muted hover:bg-hover'" @auxclick="$event.button === 1 && close(x)" @mousedown.middle.prevent>
            <button type="button" role="tab" :aria-selected="x.key === activeKey" :tabindex="x.key === activeKey ? 0 : -1" class="flex h-full items-center gap-1.5 pl-3 pr-1 focus-visible:-outline-offset-2" :title="`${x.state.request.method} ${x.state.request.url}`" @click="select(x)"><span class="font-mono text-2xs font-semibold" :class="methodClass(x.state.request.method, x.state.request.kind)">{{ methodLabel(x.state.request.method, x.state.request.kind) }}</span><span class="max-w-44 truncate">{{ nameOf(x) }}</span><span v-if="x.dirty.value" class="size-1.5 shrink-0 rounded-full bg-accent" role="img" :aria-label="t('api.pane.request.unsaved')" :title="t('api.pane.request.unsaved')" /></button>
            <button type="button" tabindex="-1" class="icon-btn size-[18px]!" :aria-label="t('tabs.closeNamed', { name: nameOf(x) })" @click="close(x)"><X :size="11" aria-hidden="true" /></button>
          </div>
        </div>
        <IconButton class="ml-0.5 self-center" :icon="Plus" :size="14" :label="t('api.pane.tree.newRequest')" @click="create()" />
        <IconButton v-if="roomBeside && requests.length" class="ml-auto mr-1 self-center" :icon="beside ? Rows2 : Columns2" :size="14" :label="t(beside ? 'api.pane.layout.below' : 'api.pane.layout.beside')" @click="beside = !beside" />
      </div>
      <div class="relative min-h-0 flex-1">
        <template v-for="x in requests" :key="x.key"><RequestView v-if="visited.has(x.key)" v-show="x.key === activeKey" :ref="(el) => setView(x.key, el)" class="absolute inset-0" :tab="x" :beside="beside && roomBeside" :shown="visible && x.key === activeKey" @save="save(x)" @conflict="dialog = { type: 'conflict', tab: x }" @sent="historyStamp++" /></template>
        <UiEmpty v-if="!requests.length" :title="t('api.pane.start.title')" :body="t('api.pane.start.body')"><button type="button" class="btn" @click="create()">{{ t("api.pane.tree.newRequest") }}</button><button v-if="!sideOpen" type="button" class="btn btn-quiet" @click="sideOpen = true">{{ t("api.pane.start.browse") }}</button></UiEmpty>
      </div>
    </div>
    <SaveDialog v-if="dialog?.type === 'save'" :name="dialog.tab.title" :folder-id="dialog.tab.state.request.folderId" :folders="api.treeOf(id)?.folders ?? []" :closing="dialog.closing" @save="onSaveDialog" @discard="onSaveClosed(true)" @close="onSaveClosed(false)" />
    <CloseDialog v-else-if="dialog?.type === 'close'" :name="nameOf(dialog.tab)" @answer="dialog.done" />
    <ConflictDialog v-else-if="dialog?.type === 'conflict' && dialog.tab.state.conflict" :mine="dialog.tab.state.request" :other="dialog.tab.state.conflict.request" :busy="dialog.tab.state.saving" @mine="write(dialog.tab, true)" @other="takeOther(dialog.tab)" @close="dialog = null" />
    <CookiesDialog v-else-if="dialog?.type === 'cookies'" :collection-id="id" @close="dialog = null" />
    <VariablesDialog v-else-if="dialog?.type === 'variables'" :variables="variables" @close="dialog = null" @edit="((dialog = null), manage())" />
  </div>
</template>
