<script setup lang="ts">
import { autocompletion } from "@codemirror/autocomplete";
import { openSearchPanel } from "@codemirror/search";
import { Compartment, EditorState, Prec } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { CompletionTable } from "@/ipc/bindings/CompletionTable";
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import { dbStatementAt } from "@/ipc/commands";
import { baseExtensions } from "@/lib/codemirror";
import { queryLanguage } from "@/lib/query-language";

const props = defineProps<{ driver: DbDriver; tables: CompletionTable[]; defaultSchema: string | null; initial: string; label: string }>();
const emit = defineEmits<{ run: []; runAll: []; save: []; change: [text: string] }>();
const box = ref<HTMLElement | null>(null);
const language = new Compartment();
let view: EditorView | undefined;

const lang = () => queryLanguage(props.driver, props.tables, props.defaultSchema);

onMounted(() => {
  const on = (key: string, run: () => void) => ({ key, preventDefault: true, run: () => (run(), true) });
  view = new EditorView({
    parent: box.value!,
    state: EditorState.create({
      doc: props.initial,
      extensions: [
        Prec.highest(keymap.of([on("Mod-Enter", () => emit("run")), on("Mod-Shift-Enter", () => emit("runAll")), on("Mod-s", () => emit("save"))])),
        ...baseExtensions(),
        autocompletion({ icons: false }),
        language.of(lang()),
        EditorView.contentAttributes.of({ "aria-label": props.label }),
        EditorView.updateListener.of((u) => u.docChanged && emit("change", u.state.doc.toString())),
      ],
    }),
  });
});
watch(() => props.tables, () => view?.dispatch({ effects: language.reconfigure(lang()) }));
onBeforeUnmount(() => view?.destroy());

/** Selection or, without one, the statement under the cursor (or the last one before it). */
async function current(): Promise<string> {
  if (!view) return "";
  const { state } = view;
  const main = state.selection.main;
  if (!main.empty) return state.sliceDoc(main.from, main.to);
  // The core splits the script when running it: asking it avoids two readings of the same text.
  const range = await dbStatementAt(props.driver, state.doc.toString(), main.head);
  return range ? state.sliceDoc(range[0], range[1]) : state.doc.toString();
}
function replaceSelection(transform: (text: string) => string) {
  if (!view) return;
  const { state } = view;
  const main = state.selection.main;
  const [from, to] = main.empty ? [0, state.doc.length] : [main.from, main.to];
  view.dispatch({ changes: { from, to, insert: transform(state.sliceDoc(from, to)) }, selection: main.empty ? { anchor: 0 } : { anchor: from } });
}
defineExpose({
  text: () => view?.state.doc.toString() ?? props.initial,
  current,
  replaceSelection,
  focus: () => view?.focus(),
  find: () => view && openSearchPanel(view),
});
</script>
<template><div ref="box" class="h-full overflow-hidden" /></template>
