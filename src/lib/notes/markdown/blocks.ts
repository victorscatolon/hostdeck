/** Code blocks that are drawn instead of shown as code. */
import { defineAsyncComponent, type Component } from "vue";
import MathView from "@/components/notes/editor/MathView.vue";
import MermaidView from "@/components/notes/editor/MermaidView.vue";
import QueryBlock from "@/components/notes/editor/QueryBlock.vue";
import { fenceLanguage } from "./languages";

const BaseEmbed = defineAsyncComponent(() => import("@/components/notes/editor/BaseEmbed.vue")) as Component;

export const isDrawn = (info: string) => /^(mermaid|base|query|math|latex)$/.test(fenceLanguage(info));
export function blockComponent(info: string, code: string): { component: Component; props: Record<string, unknown> } | null {
  switch (fenceLanguage(info)) {
    case "mermaid":
      return { component: MermaidView as Component, props: { code } };
    case "math":
    case "latex":
      return { component: MathView as Component, props: { tex: code, display: true } };
    case "base":
      return { component: BaseEmbed, props: { source: code } };
    case "query":
      return { component: QueryBlock as Component, props: { query: code.trim() } };
    default:
      return null;
  }
}
