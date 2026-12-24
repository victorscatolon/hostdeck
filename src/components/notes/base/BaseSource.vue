<script setup lang="ts">
import { yaml } from "@codemirror/lang-yaml";
import { openSearchPanel } from "@codemirror/search";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { baseExtensions } from "@/lib/codemirror";

const props = defineProps<{ source: string; label: string }>();
const emit = defineEmits<{ change: [source: string] }>();
const box = ref<HTMLElement | null>(null);
let view: EditorView | undefined;
/** CodeMirror uses `\n`; the file keeps what it has. */
const eol = () => (props.source.includes("\r\n") ? "\r\n" : "\n");
const text = () => props.source.replaceAll("\r\n", "\n");
let applying = false;
onMounted(() => {
  view = new EditorView({
    parent: box.value!,
    state: EditorState.create({
      doc: text(),
      extensions: [
        ...baseExtensions(),
        yaml(),
        EditorView.contentAttributes.of({ "aria-label": props.label }),
        EditorView.updateListener.of((u) => {
          if (u.docChanged && !applying) emit("change", u.state.doc.toString().replaceAll("\n", eol()));
        }),
      ],
    }),
  });
  view.focus();
});
watch(() => props.source, () => {
  const next = text();
  if (!view || next === view.state.doc.toString()) return;
  applying = true;
  view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: next }, selection: { anchor: Math.min(view.state.selection.main.head, next.length) } });
  applying = false;
});
onBeforeUnmount(() => view?.destroy());
defineExpose({ focus: () => view?.focus(), find: () => view && openSearchPanel(view) });
</script>
<template><div ref="box" class="h-full overflow-hidden" /></template>
