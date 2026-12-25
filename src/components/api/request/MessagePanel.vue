<script setup lang="ts">
import { FileJson2, SendHorizontal, WandSparkles } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { formatJson } from "@/lib/api/format";
import type { RequestTab } from "@/lib/api/request-tab";
import { useUi } from "@/stores/ui";
import { LazyCodeEditor } from "../fields/lazy";

/** What is sent in a WebSocket or in a gRPC call. */
const props = defineProps<{ tab: RequestTab; variables: ApiVisibleVariable[]; template: string; /** More than one message can be sent. */ streaming: boolean }>();
const emit = defineEmits<{ send: []; save: [] }>();
const { t } = useI18n();
const ui = useUi();
const request = computed(() => props.tab.state.request);
const grpc = computed(() => request.value.kind === "grpc");
const text = computed({ get: () => (grpc.value ? request.value.grpc.message : request.value.body.raw), set: (v) => (grpc.value ? (request.value.grpc.message = v) : (request.value.body.raw = v)) });
const open = computed(() => props.tab.talk.state.phase === "open");
const language = computed(() => (grpc.value || request.value.body.language === "json" ? "json" : "text"));
const send = () => props.tab.talk.send(text.value).catch(ui.fail);
function format() {
  const done = formatJson(text.value);
  if (done === null) ui.info(t("api.pane.body.formatFailed"), t("api.pane.body.formatFailedBody"));
  else text.value = done;
}
</script>
<template>
  <div class="flex h-full min-h-0 flex-col">
    <div class="flex h-[34px] shrink-0 items-center gap-1.5 px-2">
      <button v-if="streaming" type="button" class="btn h-6! px-2! text-xs" :disabled="!open || tab.talk.state.finished || (!text && grpc)" @click="send"><SendHorizontal :size="12" aria-hidden="true" />{{ t("api.pane.message.send") }}</button>
      <span class="min-w-0 truncate px-1 text-xs text-faint">{{ t(grpc ? (streaming ? "api.pane.grpc.messageStream" : "api.pane.grpc.message") : open ? "api.pane.message.ready" : "api.pane.message.connectFirst") }}</span>
      <span class="flex-1" />
      <UiSelect v-if="!grpc" class="h-6! w-24! text-xs" :model-value="language" :options="[{ value: 'json', label: 'JSON' }, { value: 'text', label: t('api.pane.body.text') }]" :label="t('api.pane.body.language')" @update:model-value="request.body.language = $event as 'json' | 'text'" />
      <IconButton v-if="template" :icon="FileJson2" :size="14" :label="t('api.pane.grpc.template')" @click="text = template" />
      <IconButton v-if="language === 'json' && text.trim()" :icon="WandSparkles" :size="14" :label="t('api.pane.body.format')" @click="format" />
    </div>
    <div class="min-h-0 flex-1 border-t border-line"><LazyCodeEditor v-model="text" :language="language" :variables="variables" :label="t('api.pane.message.compose')" @send="open && streaming ? send() : emit('send')" @save="emit('save')" /></div>
  </div>
</template>
