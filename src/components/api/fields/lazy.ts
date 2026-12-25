import { defineAsyncComponent, type Component } from "vue";
import type { JsonItem } from "@/lib/json-at";

/** CodeMirror is only downloaded when an editor is shown. */
export const LazyCodeEditor: Component = defineAsyncComponent(() => import("./CodeEditor.vue") as Promise<Component>);
export interface CodeEditorHandle {
  focus: () => void;
  find: () => void;
  goTo: (line: number) => void;
  insert: (text: string) => void;
  at: (x: number, y: number) => { selected: string; line: string; json: JsonItem | null } | null;
}
