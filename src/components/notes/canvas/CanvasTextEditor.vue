<script setup lang="ts">
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { markdown } from "@codemirror/lang-markdown";
import { EditorState, Prec } from "@codemirror/state";
import { drawSelection, EditorView, keymap } from "@codemirror/view";
import { onBeforeUnmount, onMounted, ref, watch } from "vue";

/** Editor of a card. Without line numbers or panels: the card is small. */
const props = defineProps<{ text: string; label: string }>();
const emit = defineEmits<{ change: [text: string]; done: [refocus: boolean] }>();
const box = ref<HTMLElement | null>(null);
let view: EditorView | undefined;

const theme = EditorView.theme({
  "&": { height: "100%", color: "var(--text)", fontSize: "13px" },
  "&.cm-focused": { outline: "none" },
  ".cm-scroller": { fontFamily: "var(--font-sans)", lineHeight: "1.5" },
  ".cm-content": { padding: "10px 12px", caretColor: "var(--accent)" },
  ".cm-line": { padding: "0" },
  ".cm-cursor": { borderLeftColor: "var(--accent)", borderLeftWidth: "2px" },
  "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground": { background: "var(--accent-soft)" },
});

onMounted(() => {
  const finish = () => (emit("done", true), true);
  view = new EditorView({
    parent: box.value!,
    state: EditorState.create({
      doc: props.text,
      selection: { anchor: props.text.length },
      extensions: [
        Prec.highest(keymap.of([{ key: "Escape", run: finish }, { key: "Mod-Enter", run: finish }])),
        history(),
        drawSelection({ cursorBlinkRate: 0 }),
        markdown(),
        EditorView.lineWrapping,
        theme,
        keymap.of([...defaultKeymap, ...historyKeymap]),
        EditorView.contentAttributes.of({ "aria-label": props.label }),
        EditorView.updateListener.of((u) => u.docChanged && emit("change", u.state.doc.toString())),
        EditorView.domEventHandlers({ blur: () => void setTimeout(() => document.hasFocus() && !view?.hasFocus && emit("done", false)) }),
      ],
    }),
  });
  view.focus();
});
/** The card changed in another pane or in the sync while being edited. */
watch(() => props.text, (text) => {
  if (view && text !== view.state.doc.toString()) view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text } });
});
onBeforeUnmount(() => {
  view?.destroy();
  view = undefined;
});
</script>
<template><div ref="box" class="size-full overflow-hidden" /></template>
