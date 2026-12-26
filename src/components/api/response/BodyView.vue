<script setup lang="ts">
import { Braces, Copy, FileDown, KeyRound, ListFilter, Search, WrapText } from "@lucide/vue";
import { save, shownPath } from "@/lib/dialog";
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ApiLanguage } from "@/ipc/bindings/ApiLanguage";
import type { ApiResponse } from "@/ipc/bindings/ApiResponse";
import type { AppError } from "@/ipc/bindings/AppError";
import { apiPreviewOpen, apiResponseBytes, apiResponseSave, apiResponseText } from "@/ipc/commands";
import { bodyKind, fileName, formatText } from "@/lib/api/response";
import { failApi } from "@/lib/api/errors";
import { copyText } from "@/lib/clipboard";
import { displayCombo } from "@/lib/combo";
import { isCode, toAppError } from "@/lib/errors";
import { formatBytes, formatNumber } from "@/lib/format";
import { useUi } from "@/stores/ui";
import { LazyCodeEditor, type CodeEditorHandle } from "../fields/lazy";
import SegmentedTabs from "../fields/SegmentedTabs.vue";

const props = defineProps<{ response: ApiResponse; title: string; visualizer: boolean; /** Offers to send again when the core no longer has the body. */ onResend?: () => void }>();
const { t } = useI18n();
const ui = useUi();
type Mode = "pretty" | "raw" | "preview";
/** What the editor shows without becoming slow; the whole body is one click away, in a file. */
const LIMIT = 1_000_000;
const MAX_IMAGE = 30 << 20;

const kind = computed(() => bodyKind(props.response));
const inCore = computed(() => props.response.id !== "");
const isText = computed(() => props.response.text !== null);
const previews = computed(() => kind.value === "image" || kind.value === "pdf" || ((kind.value === "html" || props.visualizer) && inCore.value));
const modes = computed(() => [
  ...(isText.value && kind.value !== "empty" ? (["pretty", "raw"] as const).map((id) => ({ id, label: t(`api.pane.body.view.${id}`) })) : []),
  ...(previews.value ? [{ id: "preview" as Mode, label: t("api.pane.body.view.preview") }] : []),
]);
const mode = ref<Mode>("pretty");
const wrap = ref(localStorage.getItem("api.wrap") !== "0");
const editor = ref<CodeEditorHandle | null>(null);

const text = ref("");
const language = ref<ApiLanguage>("text");
const truncated = ref(false);
const limit = ref(LIMIT);
const loading = ref(false);
const error = ref<AppError | null>(null);
/** Released by the core, as in an entry of the history: only the beginning is here. */
const released = ref(false);

const canFilter = computed(() => inCore.value && !released.value && ["json", "xml", "html"].includes(props.response.language));
const filterOpen = ref(false);
const filter = ref("");
const filterError = ref<AppError | null>(null);
const filterBox = ref<HTMLInputElement | null>(null);
let turn = 0;
function useLocal() {
  const r = props.response;
  text.value = mode.value === "pretty" ? formatText(r.text ?? "", r.language) : (r.text ?? "");
  language.value = r.language;
  truncated.value = r.textTruncated;
}
async function load() {
  if (!isText.value || mode.value === "preview" || kind.value === "empty") return;
  const mine = ++turn;
  error.value = filterError.value = null;
  if (!inCore.value || released.value) return useLocal();
  loading.value = true;
  const query = filterOpen.value ? filter.value.trim() : "";
  try {
    const out = await apiResponseText(props.response.id, mode.value === "pretty" || !!query, query, limit.value);
    if (mine !== turn) return;
    text.value = out.text;
    language.value = out.language;
    truncated.value = out.truncated;
  } catch (e) {
    if (mine !== turn) return;
    if (isCode(e, "notFound")) {
      released.value = true;
      useLocal();
    } else if (query) filterError.value = toAppError(e);
    else error.value = toAppError(e);
  } finally {
    if (mine === turn) loading.value = false;
  }
}
watch(() => props.response, () => {
  mode.value = modes.value[0]?.id ?? "pretty";
  limit.value = LIMIT;
  released.value = false;
  text.value = "";
  void load();
}, { immediate: true });
watch(mode, () => void load());
let timer: ReturnType<typeof setTimeout> | undefined;
watch(filter, () => {
  clearTimeout(timer);
  timer = setTimeout(() => void load(), 250);
});
async function toggleFilter() {
  filterOpen.value = !filterOpen.value;
  if (filterOpen.value) {
    await nextTick();
    filterBox.value?.focus();
  }
  if (filter.value) void load();
}
function more() {
  limit.value *= 5;
  void load();
}
watch(wrap, (on) => localStorage.setItem("api.wrap", on ? "1" : "0"));

// Image
const image = ref<string | null>(null);
const imageError = ref(false);
function dropImage() {
  if (image.value) URL.revokeObjectURL(image.value);
  image.value = null;
  imageError.value = false;
}
watch([() => props.response, mode], async () => {
  dropImage();
  const r = props.response;
  if (kind.value !== "image" || mode.value !== "preview" || !r.id || r.size > MAX_IMAGE) return;
  try {
    const bytes = await apiResponseBytes(r.id);
    if (r === props.response && mode.value === "preview") image.value = URL.createObjectURL(new Blob([bytes], { type: r.contentType.split(";")[0] }));
  } catch (e) {
    if (isCode(e, "notFound")) released.value = true;
    imageError.value = true;
  }
}, { immediate: true });
onBeforeUnmount(() => {
  turn++;
  clearTimeout(timer);
  dropImage();
});

const copy = () => copyText(text.value).then(() => ui.ok(t("secret.copied"), truncated.value ? t("api.pane.response.copiedPart") : undefined), failApi);
const copyPart = (part: string) => copyText(part).then(() => ui.ok(t("secret.copied")), failApi);
/** Made when the menu opens, for the line under the pointer. */
const lineMenu = shallowRef<MenuItem[]>([]);
function readLine(e: MouseEvent) {
  const found = editor.value?.at(e.clientX, e.clientY);
  if (!found) return void (lineMenu.value = []);
  const { selected, line, json } = found;
  const whole = selected || (json?.text ?? line);
  lineMenu.value = [
    ...(json
      ? [
          { label: t("api.pane.response.copyKey"), icon: KeyRound, disabled: json.key === null, run: () => void copyPart(json.key ?? "") },
          { label: t("api.pane.response.copyValue"), icon: Braces, disabled: json.value === null, run: () => void copyPart(json.value ?? "") },
        ]
      : []),
    { label: t("common.copy"), icon: Copy, disabled: !whole, run: () => void copyPart(whole) },
  ];
}
async function toFile() {
  try {
    const path = await save({ defaultPath: fileName(props.response, props.title) });
    if (!path) return;
    await apiResponseSave(props.response.id, path);
    ui.ok(t("api.pane.response.saved"), shownPath(path));
  } catch (e) {
    failApi(e);
  }
}
const openPreview = () => apiPreviewOpen(props.response.id).catch(failApi);
defineExpose({ find: () => editor.value?.find(), toFile });
</script>
<template>
  <UiEmpty v-if="kind === 'empty' && !previews" small :title="t('api.pane.response.empty')" :body="t(response.status === 204 || response.status === 304 ? 'api.pane.response.emptyExpected' : 'api.pane.response.emptyBody')" />
  <div v-else class="flex h-full min-h-0 flex-col">
    <div class="flex h-[30px] shrink-0 items-center gap-0.5 border-b border-line px-2">
      <SegmentedTabs v-if="modes.length" v-model="mode" :items="modes" :label="t('api.pane.body.view.label')" />
      <span class="flex-1" /><UiSpinner v-if="loading" :size="12" class="mr-1 text-muted" />
      <template v-if="mode !== 'preview' && isText">
        <IconButton v-if="canFilter" class="size-6!" :icon="ListFilter" :size="13" :label="t(response.language === 'json' ? 'api.pane.body.filterJson' : 'api.pane.body.filterXml')" :on="filterOpen" @click="toggleFilter" />
        <IconButton class="size-6!" :icon="Search" :size="13" :label="t('api.pane.response.search')" :combo="displayCombo('Mod+F')" @click="editor?.find()" />
        <IconButton class="size-6!" :icon="WrapText" :size="13" :label="t('api.pane.response.wrap')" :on="wrap" :aria-pressed="wrap" @click="wrap = !wrap" />
        <IconButton class="size-6!" :icon="Copy" :size="13" :label="t('api.pane.response.copy')" @click="copy" />
      </template>
      <IconButton v-if="inCore && !released" class="size-6!" :icon="FileDown" :size="14" :label="t('api.pane.response.saveFile')" @click="toFile" />
    </div>
    <div v-if="filterOpen && canFilter && mode !== 'preview'" class="shrink-0 border-b border-line px-2 py-1">
      <input ref="filterBox" v-model="filter" type="text" class="field h-6! font-mono text-xs" spellcheck="false" autocomplete="off" :placeholder="response.language === 'json' ? '$.items[*].id' : '//item/@id'" :aria-label="t(response.language === 'json' ? 'api.pane.body.filterJson' : 'api.pane.body.filterXml')" :aria-invalid="!!filterError" @keydown.esc="toggleFilter" />
      <p v-if="filterError" role="alert" class="mt-1 text-xs text-danger">{{ filterError.message || t("api.pane.body.filterInvalid") }}</p>
    </div>
    <p v-if="released && (response.textTruncated || !isText || mode === 'preview')" role="note" class="flex shrink-0 items-center gap-2 border-b border-line px-3 py-1 text-xs"><span class="min-w-0 flex-1">{{ t("api.errors.responseGone.title") }}</span><button v-if="onResend" type="button" class="btn h-[22px]! px-2! text-xs" @click="onResend">{{ t("api.pane.response.resend") }}</button></p>
    <p v-if="response.truncated" role="note" class="shrink-0 border-b border-line px-3 py-1 text-xs text-danger">{{ t("api.pane.response.cut", { size: formatBytes(response.size) }) }}</p>
    <p v-if="truncated && mode !== 'preview' && !filterError" role="note" class="flex shrink-0 items-center gap-2 border-b border-line px-3 py-1 text-xs text-muted"><span class="min-w-0 flex-1">{{ t("api.pane.response.partial", { n: formatNumber(text.length) }) }}</span><button v-if="inCore && !released && limit < 25_000_000" type="button" class="font-medium text-accent hover:underline" :disabled="loading" @click="more">{{ t("api.pane.response.more") }}</button></p>
    <UiError v-if="error" class="m-3" :error="error" inline @retry="load" />
    <div v-else-if="mode === 'preview' && previews" class="min-h-0 flex-1 overflow-auto">
      <div v-if="kind === 'image' && !visualizer" class="grid min-h-full place-items-center p-4">
        <img v-if="image" :src="image" :alt="t('api.pane.response.image')" class="max-h-full max-w-full object-contain" @error="imageError = true" />
        <p v-else-if="imageError || response.size > MAX_IMAGE || !inCore" class="text-muted">{{ t("api.pane.response.imageFailed") }}</p>
        <UiSpinner v-else />
      </div>
      <UiEmpty v-else-if="kind === 'pdf' && !visualizer" small :title="t('api.pane.response.pdf')" :body="t('api.pane.response.pdfBody', { size: formatBytes(response.size) })"><button type="button" class="btn" :disabled="!inCore" @click="toFile">{{ t("api.pane.response.saveFile") }}</button></UiEmpty>
      <UiEmpty v-else small :title="t(visualizer ? 'api.pane.response.visualizer' : 'api.pane.response.html')" :body="t('api.pane.response.htmlBody')"><button type="button" class="btn" @click="openPreview">{{ t("api.pane.response.openPreview") }}</button></UiEmpty>
    </div>
    <UiEmpty v-else-if="!isText" small :title="t('api.pane.response.binary')" :body="t('api.pane.response.binaryBody', { type: response.contentType || '?', size: formatBytes(response.size) })"><button v-if="inCore" type="button" class="btn" @click="toFile">{{ t("api.pane.response.saveFile") }}</button></UiEmpty>
    <UiContextMenu v-else :items="lineMenu"><div class="min-h-0 flex-1" @contextmenu.capture="readLine"><LazyCodeEditor ref="editor" :model-value="text" :language="mode === 'raw' ? 'text' : language" readonly :wrap="wrap" :label="t('api.pane.response.body')" /></div></UiContextMenu>
  </div>
</template>
