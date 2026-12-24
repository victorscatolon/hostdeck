<script setup lang="ts">
import { autocompletion } from "@codemirror/autocomplete";
import { MySQL, PostgreSQL, SQLite, sql } from "@codemirror/lang-sql";
import { ensureSyntaxTree } from "@codemirror/language";
import { openSearchPanel } from "@codemirror/search";
import { Compartment, EditorState, Prec } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { CompletionTable } from "@/ipc/bindings/CompletionTable";
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import { baseExtensions } from "@/lib/codemirror";
import { completionSchema } from "@/lib/sql";

const props = defineProps<{ driver: DbDriver; tables: CompletionTable[]; defaultSchema: string | null; initial: string; label: string }>();
const emit = defineEmits<{ run: []; runAll: []; save: []; change: [text: string] }>();
const box = ref<HTMLElement | null>(null);
const language = new Compartment();
let view: EditorView | undefined;

const dialects = { mysql: MySQL, postgres: PostgreSQL, sqlite: SQLite };
const lang = () => sql({ dialect: dialects[props.driver], schema: completionSchema(props.tables), defaultSchema: props.defaultSchema ?? undefined, upperCaseKeywords: true });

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
function current(): string {
  if (!view) return "";
  const { state } = view;
  const main = state.selection.main;
  if (!main.empty) return state.sliceDoc(main.from, main.to);
  const tree = ensureSyntaxTree(state, state.doc.length, 300);
  let best: { from: number; to: number } | null = null;
  for (let n = tree?.topNode.firstChild ?? null; n; n = n.nextSibling) {
    if (n.name !== "Statement") continue;
    if (n.from <= main.head || !best) best = { from: n.from, to: n.to };
    if (n.to >= main.head) break;
  }
  return best ? state.sliceDoc(best.from, best.to) : state.doc.toString();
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
