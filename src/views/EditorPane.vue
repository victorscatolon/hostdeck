<script setup lang="ts">
import { openSearchPanel } from "@codemirror/search";
import { Compartment, EditorState } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { Database, Save } from "@lucide/vue";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { FileVersion } from "@/ipc/bindings/FileVersion";
import { fileReadText, fileWriteText } from "@/ipc/commands";
import { baseExtensions, languageFor } from "@/lib/codemirror";
import { displayCombo } from "@/lib/combo";
import { toAppError } from "@/lib/errors";
import { formatBytes } from "@/lib/format";
import type { PaneSpec } from "@/lib/layout";
import { baseName } from "@/lib/paths";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "editor" }>; visible: boolean; active: boolean }>();
const tabs = useTabs();
const ui = useUi();
const { t } = useI18n();
const name = baseName(props.pane.file.path);
const box = ref<HTMLElement | null>(null);
const loading = ref(true);
const saving = ref(false);
const dirty = ref(false);
const error = ref<AppError | null>(null);
/** The file changed on the server since it was opened. */
const stale = ref(false);
const version = ref<FileVersion | null>(null);
const cursor = ref({ line: 1, col: 1 });
/** Original line ending, kept on save: CodeMirror normalises to LF. */
const eol = ref("\n");
const status = computed(() => (saving.value ? t("editor.saving") : dirty.value ? t("editor.modified") : t("editor.saved")));
let view: EditorView | undefined;
let saved: EditorState["doc"] | undefined;
const language = new Compartment();

/** The line asked for only counts the first time the file is read. */
let placed = false;
function goTo(number: number) {
  if (!view) return;
  const { from } = view.state.doc.line(Math.min(Math.max(1, number), view.state.doc.lines));
  view.dispatch({ selection: { anchor: from }, effects: EditorView.scrollIntoView(from, { y: "center" }) });
}
async function load() {
  loading.value = true;
  error.value = null;
  try {
    const file = await fileReadText(props.pane.file);
    if (!box.value) return;
    version.value = file.version;
    stale.value = false;
    eol.value = file.content.includes("\r\n") ? "\r\n" : "\n";
    const state = EditorState.create({
      doc: file.content,
      extensions: [
        keymap.of([{ key: "Mod-s", run: () => (void save(), true) }]),
        ...baseExtensions(),
        language.of([]),
        EditorView.updateListener.of((u) => {
          if (u.docChanged) dirty.value = !!saved && !u.state.doc.eq(saved);
          if (u.selectionSet || u.docChanged) {
            const at = u.state.selection.main.head;
            const line = u.state.doc.lineAt(at);
            cursor.value = { line: line.number, col: at - line.from + 1 };
          }
        }),
      ],
    });
    saved = state.doc;
    dirty.value = false;
    if (view) view.setState(state);
    else view = new EditorView({ state, parent: box.value });
    const ext = await languageFor(name);
    if (ext) view?.dispatch({ effects: language.reconfigure(ext) });
    if (props.pane.line && !placed) goTo(props.pane.line);
    placed = true;
    if (props.active) view?.focus();
  } catch (e) {
    error.value = toAppError(e);
  } finally {
    loading.value = false;
  }
}
async function save(force = false): Promise<boolean> {
  if (!view || saving.value) return false;
  saving.value = true;
  const doc = view.state.doc;
  try {
    version.value = await fileWriteText(props.pane.file, doc.toJSON().join(eol.value), force ? null : version.value);
    saved = doc;
    stale.value = false;
    dirty.value = !view.state.doc.eq(doc);
    return true;
  } catch (e) {
    if (toAppError(e).code === "remoteChanged") stale.value = true;
    else ui.fail(e);
    return false;
  } finally {
    saving.value = false;
  }
}
const off = tabs.register(props.leafId, {
  focus: () => view?.focus(),
  find: () => view && openSearchPanel(view),
  snapshot: () => props.pane,
  goTo,
  canClose: () => !dirty.value || ui.confirm({ title: t("editor.discardTitle", { name }), body: t("editor.discardBody"), confirmLabel: t("editor.discard"), danger: true }),
});
async function runSql() {
  if (dirty.value && !(await save())) return;
  ui.open("pickDatabase", { file: props.pane.file });
}
onMounted(load);
onBeforeUnmount(() => {
  off();
  view?.destroy();
  view = undefined;
});
</script>
<template>
  <div class="flex h-full flex-col">
    <Teleport defer :to="`#pane-tools-${leafId}`">
      <button v-if="/\.sql$/i.test(name)" type="button" class="btn btn-quiet h-6! text-xs" :disabled="loading" @click="runSql"><Database :size="13" aria-hidden="true" />{{ t("runSql.menu") }}</button>
      <IconButton :icon="Save" :size="14" :label="t('common.save')" :combo="displayCombo('Mod+S')" :disabled="!dirty || saving" @click="save()" />
    </Teleport>
    <div v-if="stale" role="alert" class="flex items-center gap-2 border-b border-line bg-danger-soft px-3 py-2">
      <div class="flex-1"><p class="font-semibold">{{ t("editor.staleTitle") }}</p><p class="text-muted">{{ t("editor.staleBody") }}</p></div>
      <button type="button" class="btn" @click="load">{{ t("editor.reload") }}</button>
      <button type="button" class="btn btn-danger" :disabled="saving" @click="save(true)">{{ t("editor.overwrite") }}</button>
    </div>
    <p v-if="loading" class="flex items-center gap-2 p-4 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
    <UiError v-if="error" :error="error" @retry="load" />
    <div v-show="!loading && !error" ref="box" class="min-h-0 flex-1" />
    <footer v-if="!error" class="flex h-6 items-center gap-4 border-t border-line px-3 text-xs text-muted">
      <span role="status" :class="dirty && 'font-semibold text-text'">{{ status }}</span><span class="flex-1" />
      <span class="tabular-nums">{{ t("editor.position", cursor) }}</span><span>{{ eol === "\n" ? "LF" : "CRLF" }}</span><span v-if="version" class="tabular-nums">{{ formatBytes(version.size) }}</span>
    </footer>
  </div>
</template>
