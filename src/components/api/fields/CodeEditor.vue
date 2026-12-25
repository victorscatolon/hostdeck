<script setup lang="ts">
import { autocompletion } from "@codemirror/autocomplete";
import { openSearchPanel } from "@codemirror/search";
import { Compartment, EditorState, Prec, type Extension } from "@codemirror/state";
import { EditorView, keymap, placeholder as placeholderText } from "@codemirror/view";
import { computed, onBeforeUnmount, onMounted, ref, toRaw, watch } from "vue";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { completeVariable, editorLanguage, variableCompletion, variableSupport, type EditorLanguage, type VariableSource } from "@/lib/api/editor";
import { completePm, type PmStage } from "@/lib/api/pm-completion";
import { baseExtensions } from "@/lib/codemirror";
import { jsonAt } from "@/lib/json-at";
import { useEntities } from "@/stores/entities";

const props = defineProps<{
  modelValue: string;
  language: EditorLanguage;
  label: string;
  variables?: ApiVisibleVariable[];
  readonly?: boolean;
  wrap?: boolean;
  placeholder?: string;
  /** Script: completes `pm` as it is at that moment. */
  stage?: PmStage;
}>();
const emit = defineEmits<{ "update:modelValue": [text: string]; send: []; save: [] }>();
const entities = useEntities();
const box = ref<HTMLElement | null>(null);
const grammar = new Compartment();
const wrapping = new Compartment();
let view: EditorView | undefined;
/** Last text that left from here, not to be written back over what is being typed. */
let known = props.modelValue;

const keys = computed(() => new Set(entities.lists.credential.map((c) => c.name)));
const source: VariableSource = { list: () => toRaw(props.variables) ?? [], keys: () => keys.value };

async function setLanguage() {
  const wanted = props.language;
  const found = await editorLanguage(wanted);
  const extra: Extension[] = [];
  if (props.stage) {
    const { javascriptLanguage } = await import("@codemirror/lang-javascript");
    extra.push(javascriptLanguage.data.of({ autocomplete: completePm(() => props.stage!) }), javascriptLanguage.data.of({ autocomplete: completeVariable(source) }));
  }
  if (view && wanted === props.language) view.dispatch({ effects: grammar.reconfigure([found, ...extra]) });
}
onMounted(() => {
  const on = (key: string, run: () => void) => ({ key, preventDefault: true, run: () => (run(), true) });
  view = new EditorView({
    parent: box.value!,
    state: EditorState.create({
      doc: props.modelValue,
      extensions: [
        Prec.highest(keymap.of([on("Mod-Enter", () => emit("send")), on("Mod-s", () => emit("save"))])),
        ...baseExtensions(),
        props.readonly ? [EditorState.readOnly.of(true)] : props.stage ? autocompletion({ icons: false }) : variableCompletion(source),
        props.readonly ? [] : variableSupport(source),
        props.placeholder ? placeholderText(props.placeholder) : [],
        wrapping.of(props.wrap ? EditorView.lineWrapping : []),
        grammar.of([]),
        EditorView.contentAttributes.of({ "aria-label": props.label }),
        EditorView.updateListener.of((u) => {
          if (!u.docChanged || props.readonly) return;
          known = u.state.doc.toString();
          emit("update:modelValue", known);
        }),
      ],
    }),
  });
  void setLanguage();
});
onBeforeUnmount(() => view?.destroy());
watch(() => props.modelValue, (text) => {
  if (!view || text === known) return;
  known = text;
  view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text }, selection: { anchor: 0 }, scrollIntoView: true });
});
watch(() => [props.language, props.stage], () => void setLanguage());
watch(() => props.wrap, (on) => view?.dispatch({ effects: wrapping.reconfigure(on ? EditorView.lineWrapping : []) }));
// An empty transaction is enough for the marks to look again.
watch(() => props.variables, () => view?.dispatch({}));

defineExpose({
  /** What is under the pointer: the selected text, and the line when it is JSON. */
  at(x: number, y: number) {
    const pos = view?.posAtCoords({ x, y }, false);
    if (!view || pos === undefined) return null;
    const { from, to } = view.state.selection.main;
    return { selected: from < to && pos >= from && pos <= to ? view.state.sliceDoc(from, to) : "", line: view.state.doc.lineAt(pos).text.trim(), json: jsonAt(view.state, pos) };
  },
  focus: () => view?.focus(),
  find: () => view && openSearchPanel(view),
  /** From 1. */
  goTo(line: number) {
    if (!view) return;
    const at = view.state.doc.line(Math.min(Math.max(1, line), view.state.doc.lines));
    view.dispatch({ selection: { anchor: at.from }, effects: EditorView.scrollIntoView(at.from, { y: "center" }) });
    view.focus();
  },
  /** On its own line, after the one with the cursor. */
  insert(text: string) {
    if (!view) return;
    const line = view.state.doc.lineAt(view.state.selection.main.head);
    const insert = `${line.length ? "\n" : ""}${text}\n`;
    view.dispatch({ changes: { from: line.to, insert }, selection: { anchor: line.to + insert.length }, scrollIntoView: true, userEvent: "input" });
    view.focus();
  },
});
</script>
<template><div ref="box" class="api-editor h-full overflow-hidden" /></template>
<style>
.api-editor .cm-api-var {
  border-radius: 3px;
  background-color: var(--accent-soft);
}
.api-editor .cm-api-missing {
  background-color: var(--danger-soft);
  text-decoration: underline wavy var(--danger);
  text-underline-offset: 2px;
}
.api-editor .cm-placeholder {
  color: var(--faint);
}
.api-editor .cm-api-tip {
  max-width: 320px;
  padding: 6px 10px;
  font-size: 12px;
  color: var(--muted);
}
.api-editor .cm-api-tip-value {
  max-height: 80px;
  overflow: hidden;
  font-family: var(--font-mono);
  color: var(--text);
  overflow-wrap: anywhere;
}
</style>
