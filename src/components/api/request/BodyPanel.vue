<script setup lang="ts">
import { FileText, FolderOpen, WandSparkles, X } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { ApiBodyMode } from "@/ipc/bindings/ApiBodyMode";
import type { ApiFormField } from "@/ipc/bindings/ApiFormField";
import type { ApiLanguage } from "@/ipc/bindings/ApiLanguage";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { emptyField, emptyParam } from "@/lib/api/defaults";
import { pickFiles } from "@/lib/api/files";
import { formatJson, formatXml } from "@/lib/api/format";
import { baseName } from "@/lib/paths";
import { useUi } from "@/stores/ui";
import KeyValueTable from "../fields/KeyValueTable.vue";
import { LazyCodeEditor } from "../fields/lazy";
import VarInput from "../fields/VarInput.vue";

const request = defineModel<ApiRequest>({ required: true });
defineProps<{ variables: ApiVisibleVariable[] }>();
const emit = defineEmits<{ send: []; save: [] }>();
const { t } = useI18n();
const ui = useUi();
const body = computed(() => request.value.body);

const MODES: ApiBodyMode[] = ["none", "raw", "formData", "urlEncoded", "graphql", "file"];
const LANGUAGES: { value: ApiLanguage; label: string }[] = [{ value: "json", label: "JSON" }, { value: "xml", label: "XML" }, { value: "html", label: "HTML" }, { value: "javascript", label: "JavaScript" }, { value: "text", label: "Text" }];
const modes = computed(() => MODES.map((value) => ({ value, label: t(`api.pane.body.mode.${value}`) })));
const languages = computed(() => LANGUAGES.map((l) => (l.value === "text" ? { ...l, label: t("api.pane.body.text") } : l)));
const formattable = computed(() => (body.value.mode === "raw" && ["json", "xml"].includes(body.value.language) ? body.value.raw : body.value.mode === "graphql" ? body.value.graphqlVariables : "").trim() !== "");
function format() {
  const b = body.value;
  const graphql = b.mode === "graphql";
  const text = graphql ? b.graphqlVariables : b.raw;
  const done = graphql || b.language === "json" ? formatJson(text) : formatXml(text);
  if (done === null) return ui.info(t("api.pane.body.formatFailed"), t("api.pane.body.formatFailedBody"));
  if (graphql) b.graphqlVariables = done;
  else b.raw = done;
}
async function chooseFile() {
  const [path] = await pickFiles(request.value.collectionId, { multiple: false, title: t("api.pane.body.chooseFile") });
  if (path) body.value.filePath = path;
}
async function chooseFiles(update: (patch: Partial<ApiFormField>) => void) {
  const paths = await pickFiles(request.value.collectionId, { multiple: true, title: t("api.pane.body.chooseFiles") });
  if (paths.length) update({ files: paths });
}
const kinds = computed(() => [{ value: "text", label: t("api.pane.body.text") }, { value: "file", label: t("api.pane.body.fileField") }]);
/** Content type of each part, closed by default as it is rarely needed. */
const types = ref(false);
defineExpose({ chooseFile });
</script>
<template>
  <div class="flex h-full min-h-0 flex-col">
    <div class="flex h-[34px] shrink-0 items-center gap-1.5 px-2">
      <UiSelect class="h-6! w-44! text-xs" :model-value="body.mode" :options="modes" :label="t('api.pane.body.label')" @update:model-value="body.mode = $event as ApiBodyMode" />
      <UiSelect v-if="body.mode === 'raw'" class="h-6! w-28! text-xs" :model-value="body.language" :options="languages" :label="t('api.pane.body.language')" @update:model-value="body.language = $event as ApiLanguage" />
      <label v-if="body.mode === 'graphql'" class="flex min-w-0 items-center gap-1.5 text-xs text-muted">{{ t("api.pane.body.operation") }}<input v-model="body.graphqlOperation" type="text" class="field h-6! w-40! font-mono text-xs" spellcheck="false" autocomplete="off" /></label>
      <span class="flex-1" />
      <button v-if="body.mode === 'formData' && body.form.length" type="button" class="btn btn-quiet h-[22px]! px-2! text-xs text-muted" :aria-pressed="types" @click="types = !types">{{ t("api.pane.body.partTypes") }}</button>
      <IconButton v-if="formattable" :icon="WandSparkles" :size="14" :label="t('api.pane.body.format')" @click="format" />
    </div>
    <UiEmpty v-if="body.mode === 'none'" small :title="t('api.pane.body.none')" :body="t('api.pane.body.noneBody')" />
    <div v-else-if="body.mode === 'raw'" class="min-h-0 flex-1 border-t border-line"><LazyCodeEditor v-model="body.raw" :language="body.language" :variables="variables" :label="t('api.pane.body.label')" @send="emit('send')" @save="emit('save')" /></div>
    <div v-else-if="body.mode === 'graphql'" class="flex min-h-0 flex-1 border-t border-line">
      <div class="flex min-w-0 flex-[3] flex-col"><h3 class="px-3 py-1 text-xs font-semibold text-muted">{{ t("api.pane.body.query") }}</h3><div class="min-h-0 flex-1"><LazyCodeEditor v-model="body.graphqlQuery" language="graphql" :variables="variables" :label="t('api.pane.body.query')" @send="emit('send')" @save="emit('save')" /></div></div>
      <div class="flex min-w-0 flex-[2] flex-col border-l border-line"><h3 class="px-3 py-1 text-xs font-semibold text-muted">{{ t("api.pane.body.variables") }}</h3><div class="min-h-0 flex-1"><LazyCodeEditor v-model="body.graphqlVariables" language="json" :variables="variables" :label="t('api.pane.body.variables')" @send="emit('send')" @save="emit('save')" /></div></div>
    </div>
    <div v-else-if="body.mode === 'urlEncoded'" class="min-h-0 flex-1 overflow-y-auto pb-4"><KeyValueTable v-model="body.urlEncoded" :label="t('api.pane.body.fields')" :make="emptyParam" :variables="variables" /></div>
    <div v-else-if="body.mode === 'formData'" class="min-h-0 flex-1 overflow-y-auto pb-4">
      <KeyValueTable v-model="body.form" :label="t('api.pane.body.fields')" :make="emptyField" :variables="variables" :no-bulk="body.form.some((f) => f.file) ? t('api.pane.body.noBulk') : undefined">
        <template #type="{ row, update }"><UiSelect quiet class="h-full! w-[84px]! shrink-0 rounded-none! px-1.5! text-xs text-muted" :model-value="row.file ? 'file' : 'text'" :options="kinds" :label="t('api.pane.body.kindOf', { name: row.key })" @update:model-value="update({ file: $event === 'file' })" /></template>
        <template #value="{ row, index, update }">
          <template v-if="row.file">
            <button type="button" class="flex min-w-0 flex-1 items-center gap-1.5 px-2 text-left text-xs hover:bg-hover focus-visible:-outline-offset-2" :title="row.files.join('\n')" @click="chooseFiles(update)"><FolderOpen :size="12" class="shrink-0 text-muted" aria-hidden="true" /><span class="truncate" :class="row.files.length ? 'font-mono' : 'text-danger'">{{ row.files.length ? row.files.map(baseName).join(", ") : t("api.pane.body.chooseFiles") }}</span></button>
            <button v-if="row.files.length" type="button" class="icon-btn size-[22px]! self-center" :aria-label="t('api.pane.body.clearFiles')" @click="update({ files: [] })"><X :size="12" aria-hidden="true" /></button>
          </template>
          <VarInput v-else bare class="flex-1" :model-value="row.value" :variables="variables" :label="t('api.pane.table.valueOf', { name: row.key || index + 1 })" :placeholder="index < body.form.length ? undefined : t('api.pane.table.value')" @update:model-value="update({ value: $event })" />
          <input v-if="types && index < body.form.length" :value="row.contentType ?? ''" type="text" class="w-36 border-l border-line bg-transparent px-2 font-mono text-xs focus-visible:-outline-offset-2" :placeholder="t('api.pane.body.partType')" :aria-label="t('api.pane.body.partType')" @input="update({ contentType: ($event.target as HTMLInputElement).value.trim() || null })" />
        </template>
      </KeyValueTable>
    </div>
    <div v-else class="flex items-center gap-2 border-t border-line p-3">
      <button type="button" class="btn" @click="chooseFile"><FileText :size="13" aria-hidden="true" />{{ t("api.pane.body.chooseFile") }}</button>
      <span class="selectable min-w-0 truncate font-mono text-xs" :class="!body.filePath && 'text-muted'" :title="body.filePath ?? ''">{{ body.filePath ?? t("api.pane.body.noFile") }}</span>
      <IconButton v-if="body.filePath" :icon="X" :size="13" :label="t('api.pane.body.clearFiles')" @click="body.filePath = null" />
    </div>
  </div>
</template>
