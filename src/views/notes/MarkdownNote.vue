<script setup lang="ts">
import { isolateHistory } from "@codemirror/commands";
import { ensureSyntaxTree } from "@codemirror/language";
import { openSearchPanel } from "@codemirror/search";
import { EditorState, Transaction, type ChangeSpec } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { AArrowDown, AArrowUp, BookOpen, Code, PenLine } from "@lucide/vue";
import { computed, getCurrentInstance, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import LinkPreview from "@/components/notes/editor/LinkPreview.vue";
import MarkdownView from "@/components/notes/editor/MarkdownView.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import { registerPanel } from "@/lib/file-drag";
import type { NoteMode, PaneSpec } from "@/lib/layout";
import { insertTemplate } from "@/lib/notes/actions";
import { mediaKind } from "@/lib/notes/canvas/media";
import { openNoteDoc } from "@/lib/notes/doc";
import { registerNoteDrop } from "@/lib/notes/drop";
import { attach, linkTo, type Attachable } from "@/lib/notes/markdown/attach";
import type { NoteContext } from "@/lib/notes/markdown/context";
import { parseNote } from "@/lib/notes/markdown/grammar";
import { propertiesEnd } from "@/lib/notes/markdown/live/blocks";
import type { LiveHost } from "@/lib/notes/markdown/live/host";
import { foldCallouts } from "@/lib/notes/markdown/live/inline";
import { modeExtensions, modeSlot, noteExtensions } from "@/lib/notes/markdown/live/setup";
import { displayCombo } from "@/lib/combo";
import { followLink, isMod } from "@/lib/notes/markdown/open";
import { NOTE_SIZE, noteSizeFor } from "@/lib/notes/text-size";
import { useLinkResolver } from "@/lib/notes/markdown/resolver";
import { countWords, normalizeEol, sectionOf, stripFrontmatter } from "@/lib/notes/markdown/scan";
import { templateEdit } from "@/lib/notes/template-edit";
import { useNotes } from "@/stores/notes";
import { usePrefs } from "@/stores/prefs";
import { useTabs, type NoteAnchor } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "note" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const tabs = useTabs();
const notes = useNotes();
const ui = useUi();
const prefs = usePrefs();
const { appContext } = getCurrentInstance()!;
const { noteId } = props.pane;
const meta = computed(() => notes.noteById.get(noteId));
const notebookId = meta.value?.notebookId ?? "";

const doc = openNoteDoc(noteId);
const { body, status, error } = doc;
const origin = {};
const mode = computed<NoteMode>(() => props.pane.mode ?? "live");
const ready = ref(false);
const root = ref<HTMLElement | null>(null);
const box = ref<HTMLElement | null>(null);
const reader = ref<InstanceType<typeof MarkdownView> | null>(null);
let view: EditorView | undefined;
/** CodeMirror normalises the line breaks; the ones of the note go back on every change. */
let eol = "\n";

const links = useLinkResolver(notebookId, noteId);
const context: NoteContext = { notebookId, noteId, links, trail: [noteId], compact: false };
const follow = (link: Parameters<typeof followLink>[0], beside: boolean) => {
  if (link.type === "note" && link.target.startsWith("#")) return void reveal({ subpath: link.target });
  void followLink(link, notebookId, noteId, beside ? "row" : undefined);
};
const host: LiveHost = {
  appContext,
  context,
  follow,
  preview: (target, at) => (preview.value = { target, at, focus: true }),
};

function create() {
  if (!box.value || view) return;
  const text = body.value;
  eol = text.includes("\r\n") ? "\r\n" : "\n";
  const state = EditorState.create({
    doc: text,
    extensions: [
      ...noteExtensions(host, mode.value !== "source", { template: () => void insertTemplate(), properties: startProperties }),
      EditorView.updateListener.of((u) => {
        if (u.docChanged && !u.transactions.every((tr) => tr.annotation(Transaction.remote))) push();
        if (u.docChanged) count();
        if (u.docChanged || u.selectionSet) place(u.state);
      }),
      EditorView.domEventHandlers({ paste: (e) => paste(e) }),
    ],
  });
  view = new EditorView({ state, parent: box.value });
  ensureSyntaxTree(state, Math.min(state.doc.length, 20_000), 100);
  const effects = foldCallouts(view.state);
  const start = propertiesEnd(view.state);
  view.dispatch({ effects, selection: { anchor: start < 0 ? 0 : Math.min(start + 1, state.doc.length) } });
  count();
  ready.value = true;
  if (props.active && mode.value !== "read") view.focus();
}
function push() {
  if (view) doc.set(eol === "\n" ? view.state.doc.toString() : view.state.doc.toJSON().join(eol), origin);
}

/** Text from outside: only what differs changes, so that the cursor and the folds stay. */
function receive(text: string) {
  if (!view) return create();
  eol = text.includes("\r\n") ? "\r\n" : "\n";
  const next = normalizeEol(text);
  const now = view.state.doc.toString();
  if (next === now) return;
  let from = 0;
  const most = Math.min(now.length, next.length);
  while (from < most && now.charCodeAt(from) === next.charCodeAt(from)) from++;
  let end = 0;
  while (end < most - from && now.charCodeAt(now.length - 1 - end) === next.charCodeAt(next.length - 1 - end)) end++;
  const changes: ChangeSpec = { from, to: now.length - end, insert: next.slice(from, next.length - end) };
  view.dispatch({ changes, annotations: [Transaction.remote.of(true), Transaction.addToHistory.of(false)] });
}

const cursor = ref({ line: 1, col: 1 });
const totals = shallowRef({ words: 0, characters: 0 });
let counting: ReturnType<typeof setTimeout> | undefined;
function count() {
  clearTimeout(counting);
  counting = setTimeout(() => (totals.value = countWords(stripFrontmatter(normalizeEol(body.value)))), ready.value ? 400 : 0);
}
function place(state: EditorState) {
  const { head } = state.selection.main;
  const line = state.doc.lineAt(head);
  cursor.value = { line: line.number, col: head - line.from + 1 };
}

// Modes

const MODES = [
  { id: "live", icon: PenLine },
  { id: "source", icon: Code },
  { id: "read", icon: BookOpen },
] as const;
let lastEdit: NoteMode = mode.value === "read" ? "live" : mode.value;
function setMode(next: NoteMode) {
  if (next !== mode.value) tabs.setPane(props.leafId, { ...props.pane, mode: next, subpath: null });
}
const text = () => normalizeEol(body.value);
watch(
  mode,
  async (now, before) => {
    // The same place of the text stays at the top.
    const top = before === "read" ? reader.value?.firstVisible() : view && view.lineBlockAtHeight(view.scrollDOM.scrollTop).from;
    const atStart = before !== "read" && view?.scrollDOM.scrollTop === 0;
    if (now !== "read") lastEdit = now;
    await nextTick();
    if (now === "read") {
      if (top && !atStart) await reader.value?.reveal(top);
      root.value?.querySelector<HTMLElement>("[data-note-scroll]")?.focus({ preventScroll: true });
    } else if (view) {
      view.dispatch({ effects: modeSlot.reconfigure(modeExtensions(now !== "source")) });
      view.requestMeasure();
      if (top !== undefined && (before === "read" || !atStart)) view.dispatch({ effects: EditorView.scrollIntoView(Math.min(top, view.state.doc.length), { y: "start" }) });
      if (props.active) view.focus();
    }
  },
  { flush: "pre" },
);
/** Marks a task of the reading mode. */
function toggleTask(at: number, done: boolean) {
  if (!view || !/^\[.\]$/.test(view.state.sliceDoc(at, at + 3))) return;
  view.dispatch({ changes: { from: at + 1, to: at + 2, insert: done ? "x" : " " }, userEvent: "input.task" });
}

async function reveal(target: NoteAnchor) {
  if (!view) return;
  const { doc: lines } = view.state;
  let at: number;
  if ("line" in target) at = lines.line(Math.max(1, Math.min(target.line, lines.lines))).from;
  else {
    const now = text();
    const section = sectionOf(parseNote(now), now, target.subpath);
    if (!section) return;
    at = section.from;
  }
  if (mode.value === "read") {
    await reader.value?.reveal("subpath" in target ? target.subpath : at);
    return;
  }
  view.dispatch({ selection: { anchor: at }, effects: EditorView.scrollIntoView(at, { y: "start", yMargin: 8 }), userEvent: "select" });
  view.focus();
}

// Inserting

function insert(value: string) {
  if (!view) return;
  if (mode.value === "read") setMode(lastEdit);
  view.dispatch(view.state.replaceSelection(value), { annotations: isolateHistory.of("full"), userEvent: "input.paste", scrollIntoView: true });
  void nextTick(() => view?.focus());
}
/** Properties and text in one change, so that a single undo takes both back. */
function insertFilled(template: string) {
  if (!view) return;
  if (mode.value === "read") setMode(lastEdit);
  const { main } = view.state.selection;
  const { head, headEnd, content, from } = templateEdit(view.state.doc.toString(), normalizeEol(template), main.from);
  view.dispatch({
    changes: [{ from: 0, to: headEnd, insert: head }, { from, to: Math.max(main.to, from), insert: content }],
    selection: { anchor: head.length + from - headEnd + content.length },
    annotations: isolateHistory.of("full"),
    userEvent: "input.paste",
    scrollIntoView: true,
  });
  void nextTick(() => view?.focus());
}
function insertAt(value: string, x: number, y: number) {
  const at = mode.value === "read" ? null : view?.posAtCoords({ x, y });
  if (view && at !== null && at !== undefined) view.dispatch({ selection: { anchor: at } });
  insert(value);
}
/** An empty property, for the form to appear with something to fill in. */
function startProperties() {
  if (!view) return;
  if (propertiesEnd(view.state) < 0) view.dispatch({ changes: { from: 0, insert: "---\ntags: []\n---\n" }, userEvent: "input.properties" });
  view.scrollDOM.scrollTop = 0;
  setTimeout(() => root.value?.querySelector<HTMLElement>(".md-props [data-value]")?.focus(), 50);
}
async function attachAll(items: Attachable[]) {
  const added = await attach(notebookId, noteId, items);
  if (added.length) insert(added.join("\n"));
}
function paste(e: ClipboardEvent) {
  const files = [...(e.clipboardData?.files ?? [])];
  // Office programs send an image along with the text: the text is what was copied.
  if (!files.length || e.clipboardData?.getData("text/plain")) return false;
  e.preventDefault();
  void attachAll(files.map((file) => ({ file })));
  return true;
}
async function dropItems(items: NoteItemRef[], x: number, y: number) {
  try {
    const out: string[] = [];
    for (const item of items) {
      if (item.type === "folder") continue;
      const file = item.type === "file" ? notes.fileById.get(item.id) : undefined;
      out.push(await linkTo(noteId, item, !!file && mediaKind(file) !== "other"));
    }
    if (out.length) insertAt(out.join("\n"), x, y);
  } catch (e) {
    ui.fail(e);
  }
}

// Size of the text, the same in every note

function resizeText(key: string) {
  const size = noteSizeFor(key, prefs.value.notesFontSize);
  if (size === null) return false;
  if (size !== prefs.value.notesFontSize) void prefs.update({ notesFontSize: size }).catch(ui.fail);
  return true;
}
function onSizeKey(e: KeyboardEvent) {
  if (!isMod(e) || e.altKey || !resizeText(e.key)) return;
  e.preventDefault();
  e.stopPropagation();
}
// The editor keeps the heights of the lines it measured.
watch(() => [prefs.value.notesFontSize, prefs.value.notesFontFamily], () => view?.requestMeasure(), { flush: "post" });

// Preview of links

const preview = ref<{ target: string; at: DOMRect; focus: boolean } | null>(null);
let hovered: HTMLElement | null = null;
let closing: ReturnType<typeof setTimeout> | undefined;
const stay = () => clearTimeout(closing);
function leave() {
  stay();
  closing = setTimeout(() => preview.value && !preview.value.focus && (preview.value = null), 250);
}
function showHovered() {
  const target = hovered?.dataset.target;
  if (!hovered || target === undefined || hovered.closest(".md-preview")) return;
  stay();
  preview.value = { target, at: hovered.getBoundingClientRect(), focus: false };
}
function onOver(e: PointerEvent) {
  const link = (e.target as Element).closest<HTMLElement>("[data-target]");
  if (link === hovered) return;
  hovered = link;
  if (!link) leave();
  else if (isMod(e)) showHovered();
}
function onOut() {
  hovered = null;
  leave();
}
function onKey(e: KeyboardEvent) {
  if ((e.key === "Control" || e.key === "Meta") && !e.repeat && hovered?.isConnected) showHovered();
  // In the reading mode a link has the focus; in the editor there is a shortcut for the cursor.
  if (e.key === " " && mode.value === "read") {
    const link = (e.target as Element).closest<HTMLElement>("a[data-target]");
    if (!link) return;
    e.preventDefault();
    preview.value = { target: link.dataset.target!, at: link.getBoundingClientRect(), focus: true };
  }
}
let before: HTMLElement | null = null;
watch(preview, (p) => p?.focus && (before = document.activeElement as HTMLElement | null), { flush: "sync" });
function closePreview(refocus: boolean) {
  preview.value = null;
  if (refocus) before?.focus();
}

/** Asked a frame after the tab opens: a field of the properties may already be receiving text. */
const focus = () => {
  if (document.activeElement?.matches("input, textarea") && root.value?.contains(document.activeElement)) return;
  if (mode.value === "read") root.value?.querySelector<HTMLElement>("[data-note-scroll]")?.focus({ preventScroll: true });
  else view?.focus();
};
const cleanup: (() => unknown)[] = [
  tabs.register(props.leafId, {
    focus,
    insert,
    template: insertFilled,
    find: () => {
      // Searching needs the editor, which also draws what the reading mode shows.
      if (mode.value === "read") setMode("live");
      void nextTick(() => view && openSearchPanel(view));
    },
    reveal: (target) => void reveal(target),
    toggleMode: () => setMode(mode.value === "read" ? lastEdit : "read"),
    snapshot: () => ({ ...props.pane, subpath: null }),
  }),
];
onMounted(() => {
  doc.onChange(origin, receive);
  if (status.value !== "loading" && !(error.value && !body.value)) create();
  if (root.value) {
    cleanup.push(
      registerNoteDrop(root.value, { drop: (items, x, y) => void dropItems(items, x, y) }),
      registerPanel(`note-${props.leafId}`, {
        dir: () => ({ side: { type: "local" }, path: "" }),
        // A file of a server has to be downloaded first.
        drop(items) {
          const local = items.filter((i) => i.ref.side.type === "local");
          if (local.length < items.length) ui.info(t("notes.editor.attach.remote"));
          void attachAll(local.map((i) => ({ path: i.ref.path, name: i.name })));
        },
      }),
    );
  }
  if (props.pane.subpath) watch(ready, (r) => r && void nextTick(() => reveal({ subpath: props.pane.subpath! })), { immediate: true, once: true });
});
onBeforeUnmount(() => {
  clearTimeout(counting);
  clearTimeout(closing);
  for (const off of cleanup) off();
  view?.destroy();
  view = undefined;
  doc.release();
});
</script>
<template>
  <div ref="root" class="flex h-full min-h-0 flex-col" :data-drop-panel="`note-${leafId}`" @keydown.capture="onSizeKey" @pointerover="onOver" @pointerleave="onOut" @keydown="onKey">
    <Teleport defer :to="`#pane-tools-${leafId}`">
      <div role="group" :aria-label="t('notes.editor.size.label', { n: prefs.value.notesFontSize })" class="mr-1 flex items-center gap-0.5 border-r border-line pr-1">
        <IconButton :icon="AArrowDown" :label="t('notes.editor.size.smaller')" :combo="displayCombo('Mod+-')" :disabled="prefs.value.notesFontSize <= NOTE_SIZE.min" @click="resizeText('-')" />
        <IconButton :icon="AArrowUp" :label="t('notes.editor.size.larger')" :combo="displayCombo('Mod+=')" :disabled="prefs.value.notesFontSize >= NOTE_SIZE.max" @click="resizeText('+')" />
      </div>
      <div role="group" :aria-label="t('notes.editor.mode.label')" class="flex items-center gap-0.5">
        <IconButton v-for="m in MODES" :key="m.id" :icon="m.icon" :size="14" :label="t(`notes.editor.mode.${m.id}`)" :aria-pressed="mode === m.id" @click="setMode(m.id)" />
      </div>
    </Teleport>
    <p v-if="!ready && status === 'loading'" class="flex items-center gap-2 p-4 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
    <div v-show="mode !== 'read'" ref="box" class="min-h-0 flex-1" />
    <div v-if="mode === 'read' && ready" data-note-scroll tabindex="0" class="min-h-0 flex-1 overflow-y-auto px-6 py-4 outline-none">
      <p v-if="!body.trim()" class="text-muted">{{ t("notes.editor.empty") }}</p>
      <MarkdownView v-else ref="reader" class="mx-auto max-w-[54em]" :body="body" :note-id="noteId" :notebook-id="notebookId" tasks @toggle-task="toggleTask" />
    </div>
    <footer v-if="ready" class="flex h-6 shrink-0 items-center gap-4 border-t border-line px-3 text-xs text-muted">
      <span role="status" :class="(status === 'conflict' || status === 'error') && 'font-semibold text-danger'">{{ t(`notes.editor.status.${status}`) }}</span><span class="flex-1" />
      <span v-if="mode !== 'read'" class="tabular-nums">{{ t("editor.position", cursor) }}</span>
      <span class="tabular-nums">{{ t("notes.editor.words", { n: totals.words }, totals.words) }}</span><span class="tabular-nums">{{ t("notes.editor.characters", { n: totals.characters }, totals.characters) }}</span>
    </footer>
    <LinkPreview v-if="preview" :key="preview.target" :target="preview.target" :at="preview.at" :focus="preview.focus" :context="context" @close="closePreview" @enter="stay" @leave="leave" />
  </div>
</template>
