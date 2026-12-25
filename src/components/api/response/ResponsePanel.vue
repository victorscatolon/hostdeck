<script setup lang="ts">
import { BookmarkPlus, ShieldAlert, X } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiProgress from "@/components/ui/UiProgress.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ApiScriptError } from "@/ipc/bindings/ApiScriptError";
import { apiCertificateTrust, apiExampleSave, apiResponseText } from "@/ipc/commands";
import { failApi } from "@/lib/api/errors";
import type { RequestTab } from "@/lib/api/request-tab";
import { displayCombo } from "@/lib/combo";
import { formatBytes, formatDuration } from "@/lib/format";
import { useApi } from "@/stores/api";
import { useUi } from "@/stores/ui";
import ApiError from "../fields/ApiError.vue";
import SegmentedTabs from "../fields/SegmentedTabs.vue";
import BodyView from "./BodyView.vue";
import CertificateView from "./CertificateView.vue";
import ConsoleView from "./ConsoleView.vue";
import FailureView from "./FailureView.vue";
import MessageList from "./MessageList.vue";
import NameValues from "./NameValues.vue";
import StatusLine from "./StatusLine.vue";
import TestsView from "./TestsView.vue";
import TimingView from "./TimingView.vue";

const props = defineProps<{ tab: RequestTab; host?: string; panelId: string }>();
const emit = defineEmits<{ send: []; choose: []; script: [error: ApiScriptError | null] }>();
const { t } = useI18n();
const ui = useUi();
const api = useApi();
const s = computed(() => props.tab.sending.state);
const result = computed(() => s.value.result);
const response = computed(() => result.value?.response ?? s.value.stream);
const example = computed(() => props.tab.state.example);
const body = ref<InstanceType<typeof BodyView> | null>(null);

type View = "body" | "events" | "headers" | "cookies" | "tests" | "timing" | "certificate" | "redirects" | "console" | "failure";
const view = ref<View>("body");
const streamed = computed(() => !!s.value.stream || s.value.events.length > 0);
const views = computed(() => {
  const r = response.value;
  const res = result.value;
  const failed = !!res?.failure;
  const tests = res?.tests ?? [];
  const passed = tests.filter((x) => x.status === "passed").length;
  const list: { id: View; label: string; mark?: string | number | null; dot?: boolean }[] = [];
  const add = (id: View, mark?: string | number | null) => list.push({ id, label: t(`api.pane.view.${id}`), mark });
  if (failed) add("failure");
  if (streamed.value) add("events", s.value.events.length + s.value.dropped);
  else if (r) add("body");
  if (r) {
    add("headers", r.headers.length);
    if (r.cookies.length) add("cookies", r.cookies.length);
  }
  if (res && !example.value) add("tests", tests.length ? `${passed}/${tests.length}` : null);
  if (r && !example.value && res) add("timing");
  if (r?.tls) add("certificate");
  if (r?.redirects.length) add("redirects", r.redirects.length);
  if (res && !example.value) add("console", res.logs.length + res.scriptErrors.length || null);
  return list;
});
// Goes back to the same view in each send, when it exists; a failure always shows.
watch([result, () => s.value.stream], ([res]) => {
  if (res?.failure) view.value = "failure";
  // A script failed before anything was sent.
  else if (res && !res.response && res.scriptErrors.length) view.value = "console";
  else if (!views.value.some((v) => v.id === view.value) || (streamed.value && view.value === "body")) view.value = views.value[0]?.id ?? "body";
}, { immediate: true });
const failedTests = computed(() => result.value?.tests.filter((x) => x.status === "failed").length ?? 0);

// While it is on its way
const now = ref(Date.now());
let clock: ReturnType<typeof setInterval> | undefined;
watch(() => s.value.running, (on) => {
  clearInterval(clock);
  now.value = Date.now();
  if (on) clock = setInterval(() => (now.value = Date.now()), 100);
}, { immediate: true });
onBeforeUnmount(() => clearInterval(clock));
const elapsed = computed(() => formatDuration(Math.max(0, now.value - s.value.startedAt)));

const events = computed(() => s.value.events.map((e, i) => ({ key: s.value.dropped + i, at: e.at, direction: null, tag: e.event === "message" ? "" : e.event, text: e.data, size: null, binary: false })));

const trusting = ref(false);
async function trust() {
  const { certificate, address } = result.value!.failure!;
  trusting.value = true;
  try {
    await apiCertificateTrust(props.tab.collectionId, address!, certificate!.fingerprint);
    emit("send");
  } catch (e) {
    failApi(e);
  } finally {
    trusting.value = false;
  }
}
const review = () => ui.open("apiScripts", { collectionId: props.tab.collectionId, onAllowed: () => ui.ok(t("api.pane.scripts.allowed"), t("api.pane.scripts.allowedBody")) });

const EXAMPLE_LIMIT = 5_000_000;
async function saveExample() {
  const r = result.value!.response!;
  const requestId = props.tab.state.requestId;
  if (!requestId) return ui.info(t("api.pane.example.saveFirst"), t("api.pane.example.saveFirstBody"));
  if (r.text === null) return ui.info(t("api.pane.example.binary"), t("api.pane.example.binaryBody"));
  const name = await ui.prompt({ title: t("api.pane.example.save"), label: t("common.name"), value: `${r.status} ${r.statusText}`.trim() });
  if (!name) return;
  try {
    const text = r.id ? await apiResponseText(r.id, false, "", EXAMPLE_LIMIT) : { text: r.text, truncated: r.textTruncated };
    await apiExampleSave({ id: "", collectionId: props.tab.collectionId, requestId, name, sort: 0, status: r.status, statusText: r.statusText, headers: r.headers.map((h) => ({ key: h.name, value: h.value, enabled: true, description: "" })), body: text.text, language: r.language, extra: {} });
    ui.ok(t("api.pane.example.saved", { name }), text.truncated ? t("api.pane.example.cut") : undefined);
    await api.loadTree(props.tab.collectionId);
  } catch (e) {
    failApi(e);
  }
}
function closeExample() {
  const { state, sending } = props.tab;
  state.example = null;
  sending.clear();
}
/** `false` when there is no text to search in. */
function find(): boolean {
  if (!views.value.some((v) => v.id === "body")) return false;
  view.value = "body";
  void nextTick(() => body.value?.find());
  return true;
}
defineExpose({ find });
</script>
<template>
  <section class="flex h-full min-h-0 flex-col" :aria-label="t('api.pane.response.title')">
    <template v-if="s.running && !s.stream">
      <div class="flex h-[30px] shrink-0 items-center border-b border-line px-3 text-xs text-muted">{{ t("api.pane.response.title") }}</div>
      <div class="max-w-[360px] px-5 py-6" role="status" aria-live="polite">
        <p class="flex items-center gap-2"><UiSpinner />{{ t(s.cancelling ? "api.pane.phase.cancelling" : `api.pane.phase.${s.phase}`, { host: host ?? "" }) }}<span class="ml-auto tabular-nums text-muted" aria-hidden="true">{{ elapsed }}</span></p>
        <template v-if="s.phase === 'download'"><UiProgress class="mt-3" :done="s.received" :total="s.total" :label="t('api.pane.phase.download')" /><p class="mt-1.5 text-xs tabular-nums text-muted">{{ formatBytes(s.received) }}{{ s.total ? ` / ${formatBytes(s.total)}` : "" }}</p></template>
      </div>
    </template>
    <ApiError v-else-if="s.error && s.error.code !== 'cancelled'" class="m-3" :error="s.error" @choose="emit('choose')" />
    <UiEmpty v-else-if="s.error && !s.events.length" small :title="t('api.pane.response.cancelled')" :body="t('api.pane.response.cancelledBody')" />
    <template v-else-if="result || response">
      <div v-if="example" class="flex h-[30px] shrink-0 items-center gap-2 border-b border-line bg-accent-soft pl-3 pr-1 text-xs"><span class="min-w-0 flex-1 truncate">{{ t("api.pane.example.showing", { name: example.name }) }}</span><IconButton class="size-6!" :icon="X" :size="13" :label="t('api.pane.example.close')" @click="closeExample" /></div>
      <div class="@container shrink-0 border-b border-line">
        <div class="flex min-h-[32px] flex-wrap items-center gap-x-3 px-2 @[760px]:flex-nowrap">
          <SegmentedTabs v-model="view" class="h-[32px]" :items="views" :label="t('api.pane.view.label')" :panel="panelId" />
          <span class="hidden flex-1 @[760px]:block" />
          <div class="flex h-[28px] min-w-0 items-center gap-1 pl-1">
            <UiSpinner v-if="s.running" :size="12" class="text-muted" />
            <StatusLine v-if="response" :response="response" :live="!result" />
            <span v-if="failedTests" class="shrink-0 text-xs font-semibold text-danger">{{ t("api.pane.tests.failedCount", { n: failedTests }, failedTests) }}</span>
            <IconButton v-if="result?.response && !example" class="size-6!" :icon="BookmarkPlus" :size="14" :label="t('api.pane.example.save')" @click="saveExample" />
          </div>
        </div>
      </div>
      <div v-if="result?.scriptsBlocked" role="note" class="flex shrink-0 items-center gap-2 border-b border-line px-3 py-1 text-xs"><ShieldAlert :size="13" class="shrink-0 text-muted" aria-hidden="true" /><span class="min-w-0 flex-1">{{ t("api.pane.scripts.blocked") }}</span><button type="button" class="btn h-[22px]! px-2! text-xs" @click="review">{{ t("api.pane.scripts.review") }}</button></div>
      <p v-if="result?.unresolved.length" role="note" class="shrink-0 border-b border-line px-3 py-1 text-xs text-danger">{{ t("api.pane.response.unresolved", { names: result.unresolved.join(", ") }, result.unresolved.length) }}</p>
      <p v-if="result?.skipped" role="note" class="shrink-0 border-b border-line px-3 py-1 text-xs text-muted">{{ t("api.pane.response.skipped") }}</p>
      <div :id="panelId" role="tabpanel" class="min-h-0 flex-1" :class="!['body', 'events'].includes(view) && 'overflow-y-auto'">
        <FailureView v-if="view === 'failure' && result?.failure" :failure="result.failure" :host="host" :trusting="trusting" @retry="emit('send')" @trust="trust" @choose="emit('choose')" />
        <MessageList v-else-if="view === 'events'" :items="events" :dropped="s.dropped" :label="t('api.pane.view.events')" />
        <BodyView v-else-if="view === 'body' && response" ref="body" :response="response" :title="tab.title" :visualizer="result?.visualizer ?? false" @resend="emit('send')" />
        <NameValues v-else-if="view === 'headers' && response" :rows="response.headers" :label="t('api.pane.view.headers')" />
        <NameValues v-else-if="view === 'cookies' && response" :rows="response.cookies" :label="t('api.pane.view.cookies')" />
        <TestsView v-else-if="view === 'tests' && result" :tests="result.tests" :blocked="result.scriptsBlocked" @write="emit('script', null)" />
        <TimingView v-else-if="view === 'timing' && response" :response="response" />
        <div v-else-if="view === 'certificate' && response?.tls" class="grid gap-4 px-3 py-3">
          <p class="text-xs text-muted">{{ response.tls.protocol }} · {{ response.tls.cipher }}<template v-if="response.tls.pinned"> · <span class="text-text">{{ t("api.pane.certificate.pinned") }}</span></template></p>
          <CertificateView v-for="(c, i) in response.tls.chain" :key="c.fingerprint" :certificate="c" :title="t(i === 0 ? 'api.pane.certificate.server' : 'api.pane.certificate.authority')" />
        </div>
        <ol v-else-if="view === 'redirects' && response" class="font-mono text-xs">
          <li v-for="(h, i) in response.redirects" :key="i" class="selectable border-b border-line px-3 py-1.5 [overflow-wrap:anywhere]"><span class="font-semibold">{{ h.status }}</span> {{ h.method }} {{ h.url }}<br /><span class="text-muted">→ {{ h.location }}</span></li>
          <li class="selectable px-3 py-1.5 [overflow-wrap:anywhere]"><span class="font-semibold">{{ response.status }}</span> {{ response.url }}</li>
        </ol>
        <ConsoleView v-else-if="view === 'console' && result" :result="result" :name="tab.state.request.name" @go-to="emit('script', $event)" />
        <UiEmpty v-else-if="result?.skipped" small :title="t('api.pane.response.skipped')" />
      </div>
    </template>
    <UiEmpty v-else small :title="t('api.pane.response.none')" :body="t('api.pane.response.noneBody', { send: displayCombo('Mod+Enter') })" />
  </section>
</template>
