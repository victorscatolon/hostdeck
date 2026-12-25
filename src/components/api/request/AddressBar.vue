<script setup lang="ts">
import { Cable, CircleStop, MoreHorizontal, Save, SendHorizontal } from "@lucide/vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiMenu from "@/components/ui/UiMenu.vue";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { apiParseCurl } from "@/ipc/commands";
import { fillFrom, kindOfUrl, looksLikeCurl } from "@/lib/api/curl";
import { joinUrl, mergeQuery, pathNames, splitUrl, syncPathVars } from "@/lib/api/url";
import { displayCombo } from "@/lib/combo";
import { useUi } from "@/stores/ui";
import VarInput from "../fields/VarInput.vue";
import MethodPicker from "./MethodPicker.vue";

const request = defineModel<ApiRequest>({ required: true });
const props = defineProps<{ variables: ApiVisibleVariable[]; busy: boolean; cancelling: boolean; dirty: boolean; saving: boolean; menu: MenuItem[] }>();
const emit = defineEmits<{ send: []; cancel: []; save: [] }>();
const { t } = useI18n();
const ui = useUi();
const field = ref<InstanceType<typeof VarInput> | null>(null);

/** What is typed, that may be halfway to an address, such as `…/orders?`. */
const text = ref(joinUrl(request.value.url, request.value.query));
const read = (typed: string) => {
  const { url, query } = splitUrl(typed);
  return joinUrl(url, mergeQuery([], query));
};
watch(() => joinUrl(request.value.url, request.value.query), (joined) => {
  if (joined !== text.value && joined !== read(text.value)) text.value = joined;
});
function onType(typed: string) {
  text.value = typed;
  const { url, query } = splitUrl(typed);
  const r = request.value;
  r.kind = kindOfUrl(url, r.kind) ?? r.kind;
  if (r.url !== url) {
    r.url = url;
    r.pathVars = syncPathVars(r.pathVars, pathNames(url));
  }
  r.query = mergeQuery(r.query, query);
}
async function onPaste(e: ClipboardEvent) {
  const pasted = e.clipboardData?.getData("text/plain") ?? "";
  if (request.value.kind !== "http" || !looksLikeCurl(pasted)) return;
  e.preventDefault();
  try {
    const parsed = await apiParseCurl(pasted);
    if (!parsed) return onType(pasted.trim());
    const before = request.value;
    request.value = fillFrom(before, parsed);
    ui.toast("ok", t("api.pane.request.curlDone"), undefined, undefined, { label: t("api.pane.request.undo"), run: () => Promise.resolve(void (request.value = before)) });
  } catch (error) {
    ui.fail(error);
  }
}
const action = computed(() => (request.value.kind === "http" ? "send" : request.value.kind === "grpc" ? "invoke" : "connect"));
/** The second half of a double click must not cancel what the first one sent. */
let sentAt = 0;
function press() {
  if (!props.busy) {
    sentAt = Date.now();
    emit("send");
  } else if (!props.cancelling && Date.now() - sentAt > 400) emit("cancel");
}
defineExpose({ focus: () => field.value?.focus() });
</script>
<template>
  <div class="flex shrink-0 items-center gap-1.5 px-2 py-1.5">
    <MethodPicker v-if="request.kind === 'http'" v-model="request.method" />
    <span v-else class="shrink-0 px-1 font-mono text-xs font-semibold text-[var(--syn-type)]">{{ request.kind === "grpc" ? "gRPC" : "WS" }}</span>
    <VarInput ref="field" class="flex-1" :model-value="text" :variables="variables" :label="t('api.pane.request.address')" :placeholder="t(`api.pane.request.placeholder.${request.kind}`)" @update:model-value="onType" @enter="!busy && emit('send')" @paste="onPaste" />
    <!-- A single button, so that it keeps the focus when it changes. -->
    <button type="button" class="btn min-w-[84px]" :class="!busy && 'btn-primary'" :aria-disabled="busy && cancelling" :title="busy ? undefined : `${t(`api.pane.request.${action}`)} (${displayCombo('Mod+Enter')})`" :data-test="busy ? 'cancel' : 'send'" @click="press">
      <component :is="busy ? CircleStop : request.kind === 'webSocket' ? Cable : SendHorizontal" :size="13" :class="busy && 'text-danger'" aria-hidden="true" />{{ t(!busy ? `api.pane.request.${action}` : request.kind === "http" ? "common.cancel" : "api.pane.request.disconnect") }}
    </button>
    <IconButton :icon="Save" :size="15" :label="t('common.save')" :combo="displayCombo('Mod+S')" :disabled="saving || !dirty" @click="emit('save')" />
    <UiMenu :items="menu" align="end"><IconButton :icon="MoreHorizontal" :size="15" :label="t('api.pane.request.more')" /></UiMenu>
  </div>
</template>
