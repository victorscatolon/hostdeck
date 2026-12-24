/** Vue components as widgets of the editor. */
import { WidgetType, type EditorView } from "@codemirror/view";
import { defineComponent, h, render, type Component, type PropType } from "vue";
import { provideNote, type NoteContext } from "../context";
import { onNotesLock } from "../../lock";
import { liveHost } from "./host";

/** A widget has no parent component, so it provides the note again. */
const Scope = defineComponent({
  props: { context: { type: Object as PropType<NoteContext>, required: true } },
  setup(props, { slots }) {
    provideNote(props.context);
    return () => slots.default?.();
  },
});

export interface WidgetOptions {
  component: Component;
  props: Record<string, unknown>;
  block?: boolean;
  className?: string;
  /** Handlers that need the view. They are not part of the identity. */
  actions?: (view: EditorView, dom: HTMLElement) => Record<string, unknown>;
  /** The editor handles the clicks: they place the cursor and show the source. */
  passive?: boolean;
  height?: number;
}
const observers = new WeakMap<HTMLElement, ResizeObserver>();
/** By a hash: the key of a widget is text of the note. */
const heights = new Map<number, number>();
onNotesLock(() => heights.clear());
export const rememberedHeights = () => [...heights.keys()];
function hash(text: string): number {
  let [a, b] = [0xdeadbeef, 0x41c6ce57];
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    a = Math.imul(a ^ c, 2654435761);
    b = Math.imul(b ^ c, 1597334677);
  }
  return (b >>> 0) * 0x200000 + (a >>> 11);
}
const MAX_HEIGHTS = 500;

export class VueWidget extends WidgetType {
  private readonly key: string;
  constructor(private readonly o: WidgetOptions) {
    super();
    this.key = JSON.stringify(o.props);
  }
  override eq(other: VueWidget) {
    return other.o.component === this.o.component && other.key === this.key;
  }
  override get estimatedHeight() {
    return heights.get(hash(this.key)) ?? this.o.height ?? -1;
  }
  override ignoreEvent() {
    return !this.o.passive;
  }
  private draw(dom: HTMLElement, view: EditorView) {
    const host = view.state.facet(liveHost);
    const props = { ...this.o.props, ...this.o.actions?.(view, dom) };
    const node = h(Scope, { context: host.context }, () => h(this.o.component, props));
    node.appContext = host.appContext;
    render(node, dom);
  }
  override toDOM(view: EditorView) {
    const dom = document.createElement(this.o.block ? "div" : "span");
    dom.className = this.o.className ?? "";
    if (this.o.block) dom.classList.add("md-widget");
    this.draw(dom, view);
    if (!this.o.passive || this.o.block) {
      // Images and diagrams arrive later, and the editor only measures itself.
      let last = -1;
      const observer = new ResizeObserver(() => {
        const height = dom.offsetHeight;
        if (height === last) return;
        if (last >= 0) view.requestMeasure();
        last = height;
        if (this.o.block && height) {
          if (heights.size >= MAX_HEIGHTS) heights.clear();
          heights.set(hash(this.key), height);
        }
      });
      observer.observe(dom);
      observers.set(dom, observer);
    }
    (dom as HTMLElement & { noteComponent?: Component }).noteComponent = this.o.component;
    return dom;
  }
  override updateDOM(dom: HTMLElement & { noteComponent?: Component }, view: EditorView) {
    if (dom.noteComponent !== this.o.component || (dom.tagName === "DIV") !== !!this.o.block) return false;
    this.draw(dom, view);
    return true;
  }
  override destroy(dom: HTMLElement) {
    observers.get(dom)?.disconnect();
    render(null, dom);
  }
}
