<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useId } from "vue";
import { useI18n } from "vue-i18n";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { MenuItem } from "@/components/ui/types";
import type { ApiCall } from "@/ipc/bindings/ApiCall";
import type { ApiGrpcService } from "@/ipc/bindings/ApiGrpcService";
import type { ApiScriptError } from "@/ipc/bindings/ApiScriptError";
import { apiCode, apiOauth2Token, opCancel } from "@/ipc/commands";
import { failApi } from "@/lib/api/errors";
import { inheritedAuth } from "@/lib/api/auth";
import { newApiRequest } from "@/lib/api/defaults";
import { filesSection } from "@/lib/api/files";
import type { RequestSection, RequestTab } from "@/lib/api/request-tab";
import { inheritedSettings } from "@/lib/api/settings";
import { copyText } from "@/lib/clipboard";
import { useApi } from "@/stores/api";
import { useUi } from "@/stores/ui";
import AuthEditor from "../fields/AuthEditor.vue";
import ScriptsEditor from "../fields/ScriptsEditor.vue";
import SegmentedTabs from "../fields/SegmentedTabs.vue";
import ConversationPanel from "../response/ConversationPanel.vue";
import ResponsePanel from "../response/ResponsePanel.vue";
import AddressBar from "./AddressBar.vue";
import BodyPanel from "./BodyPanel.vue";
import CodeDialog from "./CodeDialog.vue";
import GrpcPanel from "./GrpcPanel.vue";
import HeadersPanel from "./HeadersPanel.vue";
import MessagePanel from "./MessagePanel.vue";
import ParamsPanel from "./ParamsPanel.vue";
import ScriptsDialog from "./ScriptsDialog.vue";
import SettingsPanel from "./SettingsPanel.vue";

const props = defineProps<{ tab: RequestTab; beside: boolean; shown: boolean }>();
const emit = defineEmits<{ save: []; conflict: []; sent: [] }>();
const { t } = useI18n();
const ui = useUi();
const api = useApi();
const id = useId();
const s = computed(() => props.tab.state);
const request = computed({ get: () => s.value.request, set: (v) => (s.value.request = v) });
const collection = computed(() => api.collectionById.get(props.tab.collectionId));
const folders = computed(() => api.treeOf(props.tab.collectionId)?.folders ?? []);
const variables = computed(() => api.variablesFor(props.tab.collectionId, request.value.folderId));
const host = computed(() => api.hostOf(props.tab.collectionId)?.name);
const http = computed(() => request.value.kind === "http");

// Sections
const inherited = computed(() => inheritedAuth(request.value.folderId, folders.value, collection.value?.auth ?? newApiRequest("").auth));
const settings = computed(() => inheritedSettings(request.value.folderId, folders.value, collection.value?.settings ?? newApiRequest("").settings));
const auth = computed(() => (request.value.auth.kind === "inherit" ? inherited.value.auth : request.value.auth));
const count = (list: { enabled: boolean; key: string }[]) => list.filter((p) => p.enabled && p.key).length || null;
const sections = computed(() => {
  const r = request.value;
  const all: Record<RequestSection, { mark?: number | null; dot?: boolean }> = {
    service: {},
    message: {},
    params: { mark: count([...r.query, ...r.pathVars]) },
    auth: { dot: r.auth.kind !== "inherit" && r.auth.kind !== "none" },
    headers: { mark: count(r.headers) },
    body: { dot: r.body.mode !== "none" },
    scripts: { dot: !!(r.scripts.preRequest.trim() || r.scripts.test.trim()) },
    settings: { dot: Object.values(r.settings).some((v) => v !== null) },
    description: { dot: !!r.description.trim() },
  };
  const ids: RequestSection[] = r.kind === "grpc" ? ["service", "message", "auth", "headers", "settings", "description"] : r.kind === "webSocket" ? ["message", "params", "auth", "headers", "settings", "description"] : ["params", "auth", "headers", "body", "scripts", "settings", "description"];
  return ids.map((x) => ({ id: x, label: t(x === "headers" && r.kind === "grpc" ? "api.pane.grpc.metadata" : `api.pane.section.${x}`), ...all[x] }));
});
const section = computed({ get: () => (sections.value.some((x) => x.id === s.value.section) ? s.value.section : sections.value[0].id), set: (v) => (s.value.section = v) });

// gRPC
const services = ref<ApiGrpcService[]>([]);
const method = computed(() => services.value.find((x) => x.name === request.value.grpc.service)?.methods.find((m) => m.name === request.value.grpc.method));
/** Without the description of the service, it is not known if more messages are accepted. */
const streaming = computed(() => request.value.kind === "webSocket" || (request.value.kind === "grpc" && (method.value?.clientStreaming ?? true)));

// Sending
const call = (): ApiCall => ({ request: request.value, environmentId: api.activeEnvironment(props.tab.collectionId)?.id ?? null, hostId: api.callHost(props.tab.collectionId) });
const busy = computed(() => (http.value ? props.tab.sending.state.running : props.tab.talk.live));
const asking = ref(false);
let checking = false;
let gone = false;
onBeforeUnmount(() => (gone = true));
async function send(asked = false) {
  if (busy.value || checking || s.value.loading) return;
  if (!request.value.url.trim()) return address.value?.focus();
  // Before the first run and not after it: sending twice to run a script could create two orders.
  if (!asked && http.value) {
    checking = true;
    // When it cannot be read, the core says why.
    const tree = await api.ensureTree(props.tab.collectionId).catch(() => undefined);
    checking = false;
    if (gone) return;
    if (tree?.scripts === "ask") return void (asking.value = true);
  }
  if (!http.value) return props.tab.talk.open(call());
  s.value.example = null;
  await props.tab.sending.send(call());
  emit("sent");
}
const cancel = () => (http.value ? props.tab.sending.cancel() : props.tab.talk.close()).catch(failApi);

const tokenOp = ref<string | null>(null);
async function getToken() {
  const opId = (tokenOp.value = crypto.randomUUID());
  try {
    const got = await apiOauth2Token(call(), opId);
    if (tokenOp.value !== opId) return;
    request.value.auth = got;
    ui.ok(t("api.pane.auth.gotToken"));
  } catch (e) {
    failApi(e);
  } finally {
    if (tokenOp.value === opId) tokenOp.value = null;
    if (api.deviceCode?.opId === opId) api.deviceCode = null;
  }
}
const deviceCode = computed(() => (tokenOp.value !== null && api.deviceCode?.opId === tokenOp.value ? api.deviceCode : null));
const cancelToken = () => tokenOp.value && opCancel(tokenOp.value).catch(failApi);

const coding = ref(false);
async function copyCurl() {
  try {
    await copyText(await apiCode(call(), "curl", false));
    ui.ok(t("api.pane.code.copied"), t("api.pane.code.copiedBody"));
  } catch (e) {
    failApi(e);
  }
}
const menu = computed<MenuItem[]>(() => [
  ...(http.value ? [{ label: t("api.pane.code.copyCurl"), run: () => void copyCurl() }, { label: t("api.pane.code.open"), run: () => (coding.value = true) }, { separator: true }] : []),
  { label: t("api.pane.request.discard"), disabled: !props.tab.dirty.value || !s.value.saved, run: () => void discard() },
  { label: t("api.pane.request.clearResponse"), disabled: busy.value || !(props.tab.sending.state.result || props.tab.sending.state.error || props.tab.talk.state.phase !== "idle"), run: () => clearResponse() },
]);
async function discard() {
  if (await ui.confirm({ title: t("api.pane.request.discardTitle"), body: t("common.cannotUndo"), confirmLabel: t("api.pane.request.discard"), danger: true })) await props.tab.discard();
}
function clearResponse() {
  s.value.example = null;
  props.tab.sending.clear();
  props.tab.talk.clear();
}
/** Shows where the files of the request are chosen, and asks for it when it is a single one. */
const body = ref<InstanceType<typeof BodyPanel> | null>(null);
async function chooseFiles() {
  s.value.section = filesSection(request.value);
  await nextTick();
  if (request.value.body.mode === "file") await body.value?.chooseFile();
}
async function showScript(error: ApiScriptError | null) {
  s.value.section = "scripts";
  s.value.script = { part: error?.stage ?? "test", line: null };
  await nextTick();
  s.value.script.line = error?.line ?? null;
}

// Split
const box = ref<HTMLElement | null>(null);
const ratio = ref(0.46);
const clamp = (v: number) => Math.min(0.85, Math.max(0.15, v));
function resize(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement;
  const rect = box.value!.getBoundingClientRect();
  el.setPointerCapture(e.pointerId);
  const move = (m: PointerEvent) => (ratio.value = clamp(props.beside ? (m.clientX - rect.left) / rect.width : (m.clientY - rect.top) / rect.height));
  el.addEventListener("pointermove", move);
  el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
}
function onSplitKey(e: KeyboardEvent) {
  const step = ({ ArrowUp: -0.04, ArrowLeft: -0.04, ArrowDown: 0.04, ArrowRight: 0.04 } as Record<string, number | undefined>)[e.key];
  if (!step) return;
  e.preventDefault();
  ratio.value = clamp(ratio.value + step);
}

const address = ref<InstanceType<typeof AddressBar> | null>(null);
const response = ref<InstanceType<typeof ResponsePanel> | null>(null);
function onKey(e: KeyboardEvent) {
  if (!(e.ctrlKey || e.metaKey) || e.shiftKey || e.altKey) return;
  if (e.key === "Enter") void send();
  else if (e.key.toLowerCase() === "s") emit("save");
  else if (e.key.toLowerCase() === "f") {
    // In an editor, it searches there.
    if (e.defaultPrevented || !response.value?.find()) return;
  }
  else return;
  e.preventDefault();
}
onMounted(() => props.shown && !request.value.url && address.value?.focus());
defineExpose({ focus: () => address.value?.focus(), find: () => response.value?.find(), send, call });
</script>
<template>
  <div class="flex h-full min-h-0 flex-col" @keydown="onKey">
    <p v-if="s.loading && !s.saved" class="flex items-center gap-2 p-5 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
    <UiError v-else-if="s.error" :error="s.error" @retry="tab.load()" />
    <template v-else>
      <AddressBar ref="address" v-model="request" :variables="variables" :busy="busy" :cancelling="tab.sending.state.cancelling" :dirty="tab.dirty.value || s.requestId === null" :saving="s.saving" :menu="menu" @send="send()" @cancel="cancel" @save="emit('save')" />
      <div v-if="s.conflict" role="alert" class="flex shrink-0 items-center gap-2 border-t border-line bg-danger-soft px-3 py-1 text-xs"><span class="min-w-0 flex-1">{{ t("api.pane.conflict.notice") }}</span><button type="button" class="btn h-[22px]! px-2! text-xs" @click="emit('conflict')">{{ t("api.pane.conflict.review") }}</button></div>
      <div ref="box" class="flex min-h-0 flex-1 border-t border-line" :class="beside ? 'flex-row' : 'flex-col'">
        <section class="flex min-h-0 min-w-0 flex-col" :style="{ flex: `${ratio} 1 0` }" :aria-label="t('api.pane.request.title')">
          <div class="flex h-[32px] shrink-0 items-center border-b border-line px-2"><SegmentedTabs v-model="section" :items="sections" :label="t('api.pane.request.sections')" :panel="`${id}-section`" /></div>
          <div :id="`${id}-section`" role="tabpanel" class="min-h-0 flex-1">
            <ParamsPanel v-if="section === 'params'" v-model="request" :variables="variables" />
            <div v-else-if="section === 'auth'" class="h-full overflow-y-auto"><AuthEditor v-model="request.auth" :variables="variables" :inherited="inherited" can-get-token :getting-token="tokenOp !== null" :device-code="deviceCode" @get-token="getToken" @cancel-token="cancelToken" /></div>
            <HeadersPanel v-else-if="section === 'headers'" v-model="request" :variables="variables" :has-auth="!['none', 'inherit', 'unsupported'].includes(auth.kind)" />
            <BodyPanel ref="body" v-else-if="section === 'body'" v-model="request" :variables="variables" @send="send()" @save="emit('save')" />
            <ScriptsEditor v-else-if="section === 'scripts'" v-model="request.scripts" v-model:part="s.script.part" :variables="variables" :line="s.script.line" @reached="s.script.line = null" @send="send()" @save="emit('save')" />
            <SettingsPanel v-else-if="section === 'settings'" v-model="request.settings" :inherited="settings" />
            <GrpcPanel v-else-if="section === 'service'" v-model="request" v-model:services="services" :call="call" />
            <MessagePanel v-else-if="section === 'message'" :tab="tab" :variables="variables" :template="method?.template ?? ''" :streaming="streaming" @send="send()" @save="emit('save')" />
            <div v-else class="h-full p-3"><textarea v-model="request.description" class="field h-full! max-w-[760px] resize-none! leading-relaxed" :aria-label="t('api.pane.section.description')" :placeholder="t('api.pane.request.descriptionHint')" /></div>
          </div>
        </section>
        <div class="relative shrink-0 bg-line" :class="beside ? 'w-px' : 'h-px'"><div role="separator" :aria-orientation="beside ? 'vertical' : 'horizontal'" tabindex="0" :aria-label="t('tabs.resize')" :aria-valuenow="Math.round(ratio * 100)" class="absolute z-10 hover:bg-accent/50 focus-visible:bg-accent/50" :class="beside ? 'inset-y-0 -left-[3px] w-[7px] cursor-col-resize' : 'inset-x-0 -top-[3px] h-[7px] cursor-row-resize'" @pointerdown.prevent="resize" @keydown="onSplitKey" /></div>
        <div class="min-h-0 min-w-0" :style="{ flex: `${1 - ratio} 1 0` }">
          <ResponsePanel v-if="http" ref="response" :tab="tab" :host="host" :panel-id="`${id}-response`" @send="send()" @script="showScript" @choose="chooseFiles" />
          <ConversationPanel v-else :tab="tab" :host="host" :panel-id="`${id}-response`" :streaming="streaming" @send="send()" @choose="chooseFiles" />
        </div>
      </div>
    </template>
    <CodeDialog v-if="coding" :call="call()" @close="coding = false" />
    <ScriptsDialog v-if="asking" :collection-id="tab.collectionId" @close="asking = false" @answer="send(true)" />
  </div>
</template>
