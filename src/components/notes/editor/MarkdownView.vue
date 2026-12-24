<script setup lang="ts">
import type { SyntaxNode } from "@lezer/common";
import { computed, nextTick, onBeforeUnmount, ref, watch, type VNode } from "vue";
import { provideNote } from "@/lib/notes/markdown/context";
import { groupBlocks, prepare, Renderer } from "@/lib/notes/markdown/render";
import { useLinkResolver } from "@/lib/notes/markdown/resolver";
import { childrenOf, normalizeEol, sectionOf } from "@/lib/notes/markdown/scan";
import MarkdownChunk from "./MarkdownChunk";
import PropertiesView from "./PropertiesView.vue";
import "./markdown.css";

/**
 * Markdown for reading. Used by the note, its previews and embeds, and the canvas. `noteId` and
 * `notebookId` are not expected to change: use a `key`.
 */
const props = defineProps<{
  body: string;
  /** Links are resolved from this note. */
  noteId: string | null;
  notebookId: string;
  /** For small boxes: less space, and without properties and tools on the code. */
  compact?: boolean;
  /** Only this `#heading` or `#^block`. */
  subpath?: string | null;
  /** Inside another note: without properties. */
  embedded?: boolean;
  /** Notes being shown around this one. */
  trail?: readonly string[];
  /** The boxes of the tasks can be used; see `toggle-task`. */
  tasks?: boolean;
}>();
const emit = defineEmits<{
  /** Position of the marker in the text with `\n` line breaks. */
  toggleTask: [at: number, done: boolean];
}>();

/** Blocks drawn at once; the rest of a long note follows while the app is idle. */
const CHUNK = 60;
const root = ref<HTMLElement | null>(null);
const shown = ref(1);
const text = computed(() => normalizeEol(props.body));
const doc = computed(() => prepare(text.value));
const section = computed(() => (props.subpath ? sectionOf(doc.value.tree, text.value, props.subpath) : null));
const missing = computed(() => !!props.subpath && !section.value);
const chunks = computed<SyntaxNode[][]>(() => {
  if (missing.value) return [];
  const range = section.value;
  if (range?.node) return [[range.node]];
  const nodes = childrenOf(doc.value.tree.topNode).filter((n) => !range || (n.from >= range.from && n.to <= range.to));
  return groupBlocks(nodes, text.value, CHUNK);
});
const properties = computed(() => {
  const first = doc.value.tree.topNode.firstChild;
  return !props.compact && !props.embedded && !props.subpath && first?.name === "Frontmatter" ? text.value.slice(first.from, first.to) : "";
});
const renderer = computed(() => new Renderer(doc.value, context));
const Footnotes = (): VNode | null => (section.value || shown.value < chunks.value.length ? null : renderer.value.footnotes());

const idle = typeof requestIdleCallback === "function" ? (run: () => void) => requestIdleCallback(run, { timeout: 200 }) : (run: () => void) => window.setTimeout(run, 16);
const cancel = typeof cancelIdleCallback === "function" ? cancelIdleCallback : clearTimeout;
let job = 0;
function more() {
  if (shown.value >= chunks.value.length) return;
  job = idle(() => {
    shown.value = Math.min(chunks.value.length, shown.value + 2);
    more();
  });
}
watch(chunks, () => (cancel(job), more()), { immediate: true });
onBeforeUnmount(() => cancel(job));

/** What loads later (images, embeds, the rest of the note) moves the text: for a while, or until the user acts, it goes back. */
let release = () => {};
function hold(el: HTMLElement, behavior: ScrollBehavior) {
  release();
  const observer = new ResizeObserver(() => el.scrollIntoView({ block: "start", behavior }));
  const timer = setTimeout(() => release(), 1500);
  const acts = ["wheel", "pointerdown", "keydown"] as const;
  release = () => {
    observer.disconnect();
    clearTimeout(timer);
    for (const name of acts) removeEventListener(name, release, true);
    release = () => {};
  };
  observer.observe(root.value!);
  for (const name of acts) addEventListener(name, release, true);
}
onBeforeUnmount(() => release());

/** Scrolls to a position of the text, or to a `#heading` or `#^block`. `false` if it does not exist. */
async function reveal(target: number | string, behavior: ScrollBehavior = "auto"): Promise<boolean> {
  const at = typeof target === "number" ? target : (sectionOf(doc.value.tree, text.value, target)?.from ?? -1);
  if (at < 0) return false;
  const chunk = chunks.value.findLastIndex((c) => c[0].from <= at);
  shown.value = Math.max(shown.value, chunk + 2);
  await nextTick();
  let found: HTMLElement | undefined;
  for (const el of root.value?.querySelectorAll<HTMLElement>("[data-pos]") ?? []) {
    // The positions inside an embed are of another note.
    if (el.closest(".md") !== root.value) continue;
    if (Number(el.dataset.pos) > at) break;
    found = el;
  }
  found?.scrollIntoView({ block: "start", behavior });
  if (found) hold(found, behavior);
  if (found && typeof target === "string") {
    found.classList.add("md-flash");
    setTimeout(() => found.classList.remove("md-flash"), 1200);
    if (found.tabIndex === -1) found.focus({ preventScroll: true });
  }
  return !!found;
}
/** Position of the first block on the screen, to keep the place when the mode changes. */
function firstVisible(): number {
  const top = root.value?.closest<HTMLElement>("[data-note-scroll]")?.getBoundingClientRect().top ?? 0;
  for (const el of root.value?.querySelectorAll<HTMLElement>("[data-pos]") ?? []) {
    if (el.closest(".md") === root.value && el.getBoundingClientRect().bottom > top + 4) return Number(el.dataset.pos);
  }
  return 0;
}
function onActivate(e: Event) {
  const link = (e.target as Element).closest<HTMLElement>("[data-footnote], [data-back]");
  if (!link || !root.value || link.closest(".md") !== root.value) return;
  e.preventDefault();
  const { footnote, back } = link.dataset;
  const to = root.value.querySelector<HTMLElement>(footnote ? `[data-note="${footnote}"]` : `[data-ref="${back}"]`);
  to?.scrollIntoView({ block: "center" });
  to?.focus({ preventScroll: true });
}

const context = {
  notebookId: props.notebookId,
  noteId: props.noteId,
  links: useLinkResolver(props.notebookId, props.noteId),
  trail: props.trail ?? (props.noteId ? [props.noteId] : []),
  compact: props.compact ?? false,
  toggleTask: props.tasks ? (at: number, done: boolean) => emit("toggleTask", at, done) : undefined,
  goTo: props.subpath || props.compact ? undefined : (subpath: string) => void reveal(subpath, "smooth"),
};
provideNote(context);
defineExpose({ reveal, firstVisible });
</script>
<template>
  <div ref="root" class="md selectable" :class="compact && 'md-compact'" @click="onActivate" @keydown.enter="onActivate">
    <PropertiesView v-if="properties" :source="properties" />
    <p v-if="missing" class="text-muted">{{ $t("notes.editor.sectionMissing") }}</p>
    <MarkdownChunk v-for="(nodes, i) in chunks.slice(0, shown)" :key="i" :renderer="renderer" :nodes="nodes" />
    <Footnotes />
  </div>
</template>
