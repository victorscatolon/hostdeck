<script setup lang="ts">
import { FilePlus, FolderPlus, RefreshCw, X } from "@lucide/vue";
import { computed, onBeforeUnmount } from "vue";
import { useI18n } from "vue-i18n";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import UiSwitch from "@/components/ui/UiSwitch.vue";
import type { ApiCall } from "@/ipc/bindings/ApiCall";
import type { ApiGrpcService } from "@/ipc/bindings/ApiGrpcService";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import { apiGrpcServices, opCancel } from "@/ipc/commands";
import { pickFiles } from "@/lib/api/files";
import { useSubmit } from "@/lib/use-form";
import ApiError from "../fields/ApiError.vue";

const request = defineModel<ApiRequest>({ required: true });
const props = defineProps<{ call: () => ApiCall }>();
const services = defineModel<ApiGrpcService[]>("services", { required: true });
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const grpc = computed(() => request.value.grpc);
const missingSource = computed(() => (grpc.value.reflection ? !request.value.url.trim() : !grpc.value.protoPaths.length));
let opId = "";
const read = () =>
  submit(async () => {
    opId = crypto.randomUUID();
    services.value = await apiGrpcServices(props.call(), opId);
    if (!grpc.value.service && services.value.length === 1) chooseService(services.value[0].name);
  });
const stop = () => void opCancel(opId).catch(() => undefined);
onBeforeUnmount(() => busy.value && stop());

const service = computed(() => services.value.find((s) => s.name === grpc.value.service));
const method = computed(() => service.value?.methods.find((m) => m.name === grpc.value.method));
/** What was saved stays in the list, even before asking the server. */
const withSaved = (names: string[], saved: string) => (!saved || names.includes(saved) ? names : [saved, ...names]).map((value) => ({ value, label: value }));
const serviceOptions = computed(() => withSaved(services.value.map((s) => s.name), grpc.value.service));
const methodOptions = computed(() => withSaved(service.value?.methods.map((m) => m.name) ?? [], grpc.value.method));
function chooseService(name: string) {
  grpc.value.service = name;
  const methods = services.value.find((s) => s.name === name)?.methods ?? [];
  if (!methods.some((m) => m.name === grpc.value.method)) chooseMethod(methods[0]?.name ?? "");
}
function chooseMethod(name: string) {
  const previous = method.value?.template ?? "";
  grpc.value.method = name;
  // Only what was not written by hand gives way.
  if (!grpc.value.message.trim() || grpc.value.message === previous) grpc.value.message = method.value?.template ?? "";
}
const shape = computed(() => {
  const m = method.value;
  if (!m) return "";
  return t(`api.pane.grpc.shape.${m.clientStreaming ? (m.serverStreaming ? "both" : "client") : m.serverStreaming ? "server" : "unary"}`);
});
async function addProtos() {
  const paths = await pickFiles(request.value.collectionId, { multiple: true, title: t("api.pane.grpc.addProto"), filters: [{ name: "Protocol Buffers", extensions: ["proto"] }] });
  if (paths.length) grpc.value.protoPaths = [...new Set([...grpc.value.protoPaths, ...paths])];
}
async function addInclude() {
  const [path] = await pickFiles(request.value.collectionId, { directory: true, title: t("api.pane.grpc.addInclude") });
  if (path) grpc.value.includePaths = [...new Set([...grpc.value.includePaths, path])];
}
</script>
<template>
  <div class="@container h-full overflow-y-auto px-3 py-3">
    <div class="grid max-w-[760px] gap-x-4 gap-y-3 @[520px]:grid-cols-2">
      <UiSwitch v-model="grpc.reflection" :label="t('api.pane.grpc.reflection')" :hint="t('api.pane.grpc.reflectionHint')" />
      <UiSwitch v-model="grpc.tls" :label="t('api.pane.grpc.tls')" :hint="t('api.pane.grpc.tlsHint')" />
      <div v-if="!grpc.reflection" class="@[520px]:col-span-2">
        <div class="flex gap-2"><button type="button" class="btn" @click="addProtos"><FilePlus :size="13" aria-hidden="true" />{{ t("api.pane.grpc.addProto") }}</button><button type="button" class="btn" @click="addInclude"><FolderPlus :size="13" aria-hidden="true" />{{ t("api.pane.grpc.addInclude") }}</button></div>
        <ul class="mt-1.5">
          <li v-for="(p, i) in [...grpc.protoPaths, ...grpc.includePaths]" :key="p" class="flex h-6 items-center gap-1.5 font-mono text-xs"><span class="truncate" :title="p">{{ p }}</span><button type="button" class="icon-btn size-[20px]!" :aria-label="t('common.removeItem', { name: p })" @click="i < grpc.protoPaths.length ? grpc.protoPaths.splice(i, 1) : grpc.includePaths.splice(i - grpc.protoPaths.length, 1)"><X :size="11" aria-hidden="true" /></button></li>
        </ul>
      </div>
      <div class="flex items-center gap-2 @[520px]:col-span-2">
        <button type="button" class="btn" :disabled="missingSource && !busy" @click="busy ? stop() : read()"><UiSpinner v-if="busy" /><RefreshCw v-else :size="13" aria-hidden="true" />{{ t(busy ? "common.cancel" : "api.pane.grpc.read") }}</button>
        <span class="text-xs text-muted" role="status">{{ missingSource ? t(grpc.reflection ? "api.pane.grpc.needsAddress" : "api.pane.grpc.needsProto") : services.length ? t("api.pane.grpc.found", { n: services.length }, services.length) : "" }}</span>
      </div>
      <ApiError v-if="error" class="@[520px]:col-span-2" :error="error" @retry="read" @choose="addProtos" />
      <UiField v-slot="{ id }" :label="t('api.pane.grpc.service')"><UiSelect :id="id" class="font-mono text-xs" :model-value="grpc.service" :options="serviceOptions" :disabled="!serviceOptions.length" :placeholder="t('api.pane.grpc.none')" @update:model-value="chooseService" /></UiField>
      <UiField v-slot="{ id }" :label="t('api.pane.grpc.method')" :hint="shape"><UiSelect :id="id" class="font-mono text-xs" :model-value="grpc.method" :options="methodOptions" :disabled="!methodOptions.length" :placeholder="t('api.pane.grpc.none')" @update:model-value="chooseMethod" /></UiField>
    </div>
  </div>
</template>
