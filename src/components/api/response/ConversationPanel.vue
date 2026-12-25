<script setup lang="ts">
import { CheckCheck, Eraser } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import { apiCertificateTrust } from "@/ipc/commands";
import { failApi } from "@/lib/api/errors";
import type { RequestTab } from "@/lib/api/request-tab";
import { GRPC_STATUS } from "@/lib/api/response";
import { displayCombo } from "@/lib/combo";
import ApiError from "../fields/ApiError.vue";
import SegmentedTabs from "../fields/SegmentedTabs.vue";
import FailureView from "./FailureView.vue";
import MessageList from "./MessageList.vue";
import NameValues from "./NameValues.vue";

/** `streaming`: the client can send more than one message. */
const props = defineProps<{ tab: RequestTab; host?: string; panelId: string; streaming: boolean }>();
const emit = defineEmits<{ send: []; choose: [] }>();
const { t } = useI18n();
const s = computed(() => props.tab.talk.state);
const grpc = computed(() => props.tab.state.request.kind === "grpc");
const view = ref<"messages" | "headers" | "trailers">("messages");
const views = computed(() => [
  { id: "messages" as const, label: t("api.pane.message.title"), mark: s.value.messages.length + s.value.dropped || null },
  ...(s.value.response ? [{ id: "headers" as const, label: t("api.pane.view.headers"), mark: s.value.response.headers.length }] : []),
  ...(s.value.closed?.headers.length ? [{ id: "trailers" as const, label: t("api.pane.grpc.trailers"), mark: s.value.closed.headers.length }] : []),
]);
const shown = computed(() => (views.value.some((v) => v.id === view.value) ? view.value : "messages"));
const messages = computed(() => s.value.messages.map((m) => ({ key: m.no, at: m.at, direction: m.direction, tag: "", text: m.data, size: m.size, binary: m.binary })));
const bad = computed(() => !!s.value.closed && (grpc.value ? s.value.closed.code !== 0 : ![1000, 1001, 1005].includes(s.value.closed.code)));
const status = computed(() => {
  const c = s.value.closed;
  if (s.value.phase === "opening") return t("conn.connecting");
  if (s.value.phase === "open") return t("conn.connected");
  if (!c) return "";
  const code = grpc.value ? `${c.code} ${GRPC_STATUS[c.code] ?? ""}` : String(c.code);
  return [t("api.pane.message.closed", { code }), c.reason].filter(Boolean).join(": ");
});
const trusting = ref(false);
async function trust() {
  const { certificate, address } = s.value.failure!;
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
const finish = () => props.tab.talk.finish().catch(failApi);
</script>
<template>
  <section class="flex h-full min-h-0 flex-col" :aria-label="t('api.pane.message.title')">
    <UiEmpty v-if="s.phase === 'idle'" small :title="t(grpc ? 'api.pane.grpc.idle' : 'api.pane.message.idle')" :body="t(grpc ? 'api.pane.grpc.idleBody' : 'api.pane.message.idleBody', { send: displayCombo('Mod+Enter') })" />
    <ApiError v-else-if="s.error" class="m-3" :error="s.error" @retry="emit('send')" @choose="emit('choose')" />
    <template v-else>
      <div class="flex h-[32px] shrink-0 items-center gap-2 border-b border-line px-2">
        <SegmentedTabs v-model="view" :items="views" :label="t('api.pane.view.label')" :panel="panelId" />
        <span class="flex-1" />
        <UiSpinner v-if="s.phase === 'opening'" :size="12" class="text-muted" />
        <span role="status" class="min-w-0 truncate text-xs" :class="bad ? 'font-semibold text-danger' : s.phase === 'open' ? 'text-accent' : 'text-muted'" :title="status">{{ status }}</span>
        <button v-if="grpc && streaming && s.phase === 'open' && !s.finished" type="button" class="btn h-[22px]! px-2! text-xs" :title="t('api.pane.grpc.finishHint')" @click="finish"><CheckCheck :size="12" aria-hidden="true" />{{ t("api.pane.grpc.finish") }}</button>
      </div>
      <div :id="panelId" role="tabpanel" class="min-h-0 flex-1" :class="shown !== 'messages' && 'overflow-y-auto'">
        <FailureView v-if="s.failure" :failure="s.failure" :host="host" :trusting="trusting" @retry="emit('send')" @trust="trust" @choose="emit('choose')" />
        <NameValues v-else-if="shown === 'headers' && s.response" :rows="s.response.headers" :label="t('api.pane.view.headers')" />
        <NameValues v-else-if="shown === 'trailers' && s.closed" :rows="s.closed.headers" :label="t('api.pane.grpc.trailers')" />
        <MessageList v-else :items="messages" :dropped="s.dropped" :label="t('api.pane.message.title')"><template #tools><IconButton class="size-6!" :icon="Eraser" :size="13" :label="t('api.pane.message.clear')" :disabled="!messages.length" @click="tab.talk.clearMessages()" /></template></MessageList>
      </div>
    </template>
  </section>
</template>
