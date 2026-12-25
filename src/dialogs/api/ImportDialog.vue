<script setup lang="ts">
import { open } from "@tauri-apps/plugin-dialog";
import { FileInput, FolderOpen } from "@lucide/vue";
import { computed, onBeforeUnmount, onMounted, reactive, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import ConversionNotes from "@/components/api/import/ConversionNotes.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import ApiError from "@/components/api/fields/ApiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ApiImportItem } from "@/ipc/bindings/ApiImportItem";
import type { ApiImportOptions } from "@/ipc/bindings/ApiImportOptions";
import type { ApiImportPreview } from "@/ipc/bindings/ApiImportPreview";
import type { ApiImportSource } from "@/ipc/bindings/ApiImportSource";
import type { ApiImportSummary } from "@/ipc/bindings/ApiImportSummary";
import type { AppError } from "@/ipc/bindings/AppError";
import { apiImport, apiImportPreview } from "@/ipc/commands";
import { openApi } from "@/lib/api/collections/actions";
import { FORMAT_NAMES, IMPORT_EXTENSIONS, sourceOf } from "@/lib/api/collections/formats";
import { toAppError } from "@/lib/errors";
import { registerPanel } from "@/lib/file-drag";
import { groupOptions, hostOptions } from "@/lib/options";
import { useSubmit } from "@/lib/use-form";
import { useApi } from "@/stores/api";
import type { DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["apiImport"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const api = useApi();
const { busy, error, submit } = useSubmit();
const from = ref<"files" | "text">(props.text ? "text" : "files");
const tabs = computed(() => (["files", "text"] as const).map((id) => ({ id, label: t(`api.shell.import.from.${id}`) })));
const text = ref(props.text ?? "");
const source = shallowRef<ApiImportSource | null>(null);
const options = reactive<ApiImportOptions>({ groupByPath: false, externalRefs: false, collectionId: props.collectionId ?? null, groupId: props.groupId ?? null, hostId: null });

const preview = shallowRef<ApiImportPreview | null>(null);
const failure = shallowRef<AppError | null>(null);
const reading = ref(false);
const chosen = ref(new Set<string>());
const result = shallowRef<ApiImportSummary | null>(null);
/** Only the last reading counts: the options may change meanwhile. */
let turn = 0;
async function look(next: ApiImportSource | null, keep = false) {
  const mine = ++turn;
  source.value = next;
  failure.value = error.value = null;
  if (!keep) preview.value = null;
  if (!next) return void (reading.value = false);
  reading.value = true;
  try {
    const found = await apiImportPreview(next, { ...options });
    if (mine !== turn) return;
    const before = keep && preview.value ? new Set(preview.value.items.map((i) => i.id)) : null;
    preview.value = found;
    chosen.value = new Set(found.items.filter((i) => !i.error && (!before?.has(i.id) || chosen.value.has(i.id))).map((i) => i.id));
  } catch (e) {
    if (mine === turn) {
      failure.value = toAppError(e);
      preview.value = null;
    }
  } finally {
    if (mine === turn) reading.value = false;
  }
}
const usePaths = (paths: string[]) => {
  from.value = "files";
  return look({ type: "paths", value: paths });
};
async function pickFiles() {
  const files = await open({ multiple: true, filters: [{ name: t("api.shell.import.fileTypes"), extensions: IMPORT_EXTENSIONS }, { name: t("api.shell.import.allFiles"), extensions: ["*"] }] });
  if (files?.length) await usePaths(files);
}
async function pickFolder() {
  const folder = await open({ directory: true, multiple: false });
  if (folder) await usePaths([folder]);
}
const typed = computed(() => sourceOf(text.value));
const readText = () => look(typed.value);
watch(from, () => look(null));
/** These two change what is found; the others only where it goes. */
watch([() => options.groupByPath, () => options.externalRefs], () => source.value && look(source.value, true));

// Files dropped from the system
const id = `api-import-${crypto.randomUUID()}`;
const off = registerPanel(id, {
  dir: () => (result.value ? null : { side: { type: "local" }, path: "" }),
  drop: (items) => {
    const paths = items.flatMap((i) => (i.ref.side.type === "local" ? [i.ref.path] : []));
    if (paths.length) void usePaths(paths);
  },
});
onBeforeUnmount(off);
onMounted(() => {
  if (props.paths?.length) void usePaths(props.paths);
  else if (props.text) void readText();
});

const isSpec = (i: ApiImportItem) => /^(openapi|swagger)/.test(i.format);
const isEnvironment = (i: ApiImportItem) => i.environments > 0 && !i.requests && !i.folders;
const specs = computed(() => preview.value?.items.some(isSpec) ?? false);
const hasRefs = computed(() => options.externalRefs || (preview.value?.items.some((i) => i.notes.some((n) => n.code === "externalRef")) ?? false));
const hasCollections = computed(() => preview.value?.items.some((i) => !i.error && !isEnvironment(i)) ?? false);
/** The globals belong to no collection. */
const hasEnvironments = computed(() => preview.value?.items.some((i) => !i.error && isEnvironment(i) && i.format !== "postmanGlobals") ?? false);
const available = computed(() => preview.value?.items.filter((i) => !i.error).length ?? 0);
const counts = (i: ApiImportItem) =>
  (["requests", "folders", "examples", "variables", "environments", "scripts", "secrets"] as const)
    .filter((k) => i[k] > 0)
    .map((k) => t(`api.shell.count.${k}`, { n: i[k] }, i[k]))
    .join(" · ");
function toggle(item: string, on: boolean) {
  const next = new Set(chosen.value);
  if (on) next.add(item);
  else next.delete(item);
  chosen.value = next;
}
const targets = computed(() => [{ value: "", label: t("api.shell.import.newCollection") }, ...api.collections.filter((c) => !c.link?.error).map((c) => ({ value: c.id, label: c.name }))]);
const owners = computed(() => [{ value: "", label: t("api.shell.environment.everywhere") }, ...targets.value.slice(1)]);
const groups = groupOptions(() => "api");
const hosts = hostOptions();
const hostList = computed(() => [{ value: "", label: t("api.shell.collection.direct") }, ...hosts.value]);

const run = () =>
  submit(async () => {
    if (!source.value) return;
    result.value = await apiImport(source.value, { ...options, groupId: options.collectionId ? null : options.groupId, hostId: options.collectionId ? null : options.hostId }, [...chosen.value]);
    await api.load();
    props.done?.(result.value.environmentIds);
  });
function finish(openIt: boolean) {
  const [first] = result.value?.collectionIds ?? [];
  emit("close");
  // After the dialog gives the focus back, so that the pane does not lose it.
  if (openIt && first) setTimeout(() => openApi(first), 0);
}
</script>
<template>
  <UiDialog :title="t(environments ? 'api.shell.import.environments' : 'api.shell.import.title')" :description="t('api.shell.import.body')" :width="720" @close="emit('close')">
    <div v-if="result" role="status" class="flex flex-col gap-3">
      <p class="font-semibold">{{ t("api.shell.import.done", { list: [t("api.shell.count.requests", { n: result.requests }, result.requests), ...(result.environmentIds.length ? [t("api.shell.count.environments", { n: result.environmentIds.length }, result.environmentIds.length)] : [])].join(", ") }) }}</p>
      <ConversionNotes :notes="result.notes" :title="t('api.shell.import.review')" />
    </div>
    <div v-else :data-drop-panel="id" class="flex flex-col gap-3">
      <SegmentedTabs v-model="from" :items="tabs" :label="t('api.shell.import.source')" />
      <template v-if="from === 'files'">
        <div class="flex flex-wrap items-center gap-2" :class="!source && 'rounded-md border border-dashed border-edge px-4 py-6'">
          <button type="button" class="btn" @click="pickFiles"><FileInput :size="14" aria-hidden="true" />{{ t("api.shell.import.pickFiles") }}</button>
          <button type="button" class="btn" @click="pickFolder"><FolderOpen :size="14" aria-hidden="true" />{{ t("api.shell.import.pickFolder") }}</button>
          <span class="text-muted">{{ t("api.shell.import.dropHint") }}</span>
        </div>
        <p v-if="!source" class="text-xs text-faint">{{ t("api.shell.import.formats", { list: environments ? "Postman, Insomnia, Bruno, Hoppscotch, Thunder Client, http-client.env.json, .env" : "Postman, OpenAPI, Swagger, Insomnia, Bruno, OpenCollection, HAR, cURL, .http, .env" }) }}</p>
      </template>
      <form v-else class="flex flex-col gap-2" @submit.prevent="readText">
        <textarea v-model="text" autofocus rows="6" class="field font-mono text-xs" spellcheck="false" :placeholder="t(environments ? 'api.shell.import.environmentPlaceholder' : 'api.shell.import.textPlaceholder')" :aria-label="t('api.shell.import.from.text')" />
        <div class="flex items-center gap-3">
          <button type="submit" class="btn" :disabled="!typed || reading">{{ t(typed?.type === "url" ? "api.shell.import.download" : "api.shell.import.read") }}</button>
          <span v-if="typed?.type === 'url'" class="text-xs text-muted">{{ t("api.shell.import.urlHint") }}</span>
        </div>
      </form>
      <ApiError v-if="failure" :error="failure" :on-retry="source ? () => look(source) : undefined" />
      <p v-else-if="reading && !preview" class="flex items-center gap-2 py-4 text-muted"><UiSpinner />{{ t("api.shell.import.reading") }}</p>
      <UiEmpty v-else-if="preview && !preview.items.length" small :title="t('api.shell.import.nothing')" :body="t('api.shell.import.nothingBody')" />
      <template v-else-if="preview">
        <ul class="rounded-md border border-line" :aria-busy="reading">
          <li v-for="i in preview.items" :key="i.id" class="flex items-start gap-2.5 border-b border-line px-3 py-2.5 last:border-0">
            <UiCheck class="mt-px" :model-value="chosen.has(i.id)" :disabled="!!i.error" :aria-label="i.name" @update:model-value="toggle(i.id, $event === true)" />
            <div class="min-w-0 flex-1">
              <p class="flex items-baseline gap-2"><span class="truncate font-semibold">{{ i.name }}</span><span v-if="!i.error" class="shrink-0 text-xs text-muted">{{ FORMAT_NAMES[i.format] }}</span></p>
              <p v-if="i.source" class="truncate font-mono text-xs text-faint" :title="i.source">{{ i.source }}</p>
              <ApiError v-if="i.error" class="mt-1.5" :error="i.error" />
              <template v-else>
                <p class="mt-1 tabular-nums">{{ counts(i) }}</p>
                <p v-if="i.sample.length" class="mt-0.5 flex flex-wrap gap-x-4 font-mono text-xs text-muted"><span v-for="s in i.sample" :key="s" class="max-w-full truncate">{{ s }}</span></p>
                <ConversionNotes class="mt-2" :notes="i.notes" />
              </template>
            </div>
          </li>
        </ul>
        <div v-if="hasCollections" class="grid grid-cols-3 gap-x-4 gap-y-3">
          <UiField v-slot="{ id: field }" :label="t('api.shell.import.into')"><UiSelect :id="field" :model-value="options.collectionId ?? ''" :options="targets" @update:model-value="options.collectionId = $event || null" /></UiField>
          <template v-if="!options.collectionId">
            <UiField v-slot="{ id: field }" :label="t('host.group')"><UiSelect :id="field" :model-value="options.groupId ?? ''" :options="groups" @update:model-value="options.groupId = $event || null" /></UiField>
            <UiField v-slot="{ id: field }" :label="t('api.shell.collection.host')"><UiSelect :id="field" :model-value="options.hostId ?? ''" :options="hostList" @update:model-value="options.hostId = $event || null" /></UiField>
          </template>
        </div>
        <div v-else-if="hasEnvironments" class="grid grid-cols-3 gap-x-4">
          <UiField v-slot="{ id: field }" :label="t('api.shell.environment.availableIn')"><UiSelect :id="field" :model-value="options.collectionId ?? ''" :options="owners" @update:model-value="options.collectionId = $event || null" /></UiField>
        </div>
        <div v-if="specs" class="flex flex-col items-start gap-2">
          <UiCheck :model-value="options.groupByPath" :label="t('api.shell.import.groupByPath')" @update:model-value="options.groupByPath = $event === true" />
          <UiCheck v-if="hasRefs" :model-value="options.externalRefs" :label="t('api.shell.import.externalRefs')" @update:model-value="options.externalRefs = $event === true" />
        </div>
      </template>
      <ApiError v-if="error" :error="error" />
    </div>
    <template #footer>
      <template v-if="result">
        <button type="button" class="btn" @click="finish(false)">{{ t("common.close") }}</button>
        <button v-if="result.collectionIds.length" type="button" class="btn btn-primary" @click="finish(true)">{{ t("api.shell.menu.open") }}</button>
      </template>
      <template v-else>
        <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
        <button type="button" class="btn btn-primary" :disabled="busy || reading || !available || !chosen.size" @click="run"><UiSpinner v-if="busy" />{{ t("api.shell.import.run", { n: chosen.size }, chosen.size) }}</button>
      </template>
    </template>
  </UiDialog>
</template>
