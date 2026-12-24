import type { SyntaxNode } from "@lezer/common";
import { defineComponent, type PropType } from "vue";
import type { Renderer } from "@/lib/notes/markdown/render";

/** Some blocks of a note, apart so that showing more of it does not draw the previous ones again. */
export default defineComponent({
  name: "MarkdownChunk",
  props: {
    renderer: { type: Object as PropType<Renderer>, required: true },
    nodes: { type: Array as PropType<readonly SyntaxNode[]>, required: true },
  },
  setup: (props) => () => props.renderer.blocks(props.nodes),
});
