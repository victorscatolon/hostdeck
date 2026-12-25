<script setup lang="ts">
/** Text editor that takes the place of the shell's own line. The shell only receives finished commands. */
import { acceptCompletion, autocompletion, closeBrackets, closeBracketsKeymap, closeCompletion, completionStatus, startCompletion, CompletionContext, type Completion, type CompletionResult } from "@codemirror/autocomplete";
import { defaultKeymap, history as undoHistory, historyKeymap, insertNewline } from "@codemirror/commands";
import { StreamLanguage, type StreamParser } from "@codemirror/language";
import { Compartment, EditorState, Prec, StateEffect } from "@codemirror/state";
import { Decoration, drawSelection, EditorView, keymap, placeholder, ViewPlugin, WidgetType, type DecorationSet, type ViewUpdate } from "@codemirror/view";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import type { ShellKind } from "@/ipc/bindings/ShellKind";
import { terminalComplete, terminalHistory } from "@/ipc/commands";
import { editorLook } from "@/lib/codemirror";
import { score } from "@/lib/fuzzy";
import { planCompletion, quoteFor, suggestion } from "@/lib/shell-input";

const props = defineProps<{ session: string | null; cwd: string | null; shell: ShellKind; ready: boolean }>();
const emit = defineEmits<{ submit: [command: string]; key: [data: string]; clipboard: [] }>();
const { t } = useI18n();
const box = ref<HTMLElement | null>(null);
let view: EditorView | undefined;
let recent: string[] = [];
const refreshed = StateEffect.define();

async function loadHistory() {
  // Without the history (locked vault, turned off) the editor works with what was typed here.
  const saved = await terminalHistory({ type: "local" }, "", 500).catch(() => []);
  recent = [...new Set([...recent, ...saved.map((h) => h.command)])];
  view?.dispatch({ effects: refreshed.of(null) });
}

class Ghost extends WidgetType {
  constructor(readonly text: string) {
    super();
  }
  override eq(other: Ghost) {
    return other.text === this.text;
  }
  override toDOM() {
    const el = document.createElement("span");
    el.className = "cm-ghost";
    el.textContent = this.text;
    el.setAttribute("aria-hidden", "true");
    return el;
  }
}
const ghostOf = (state: EditorState) => {
  const { main } = state.selection;
  return main.empty && main.head === state.doc.length ? suggestion(state.doc.toString(), recent) : "";
};
const ghost = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(v: EditorView) {
      this.decorations = this.draw(v.state);
    }
    update(u: ViewUpdate) {
      if (u.docChanged || u.selectionSet || u.transactions.some((tr) => tr.effects.some((e) => e.is(refreshed)))) this.decorations = this.draw(u.state);
    }
    draw(state: EditorState) {
      const text = ghostOf(state);
      return text ? Decoration.set([Decoration.widget({ widget: new Ghost(text), side: 1 }).range(state.doc.length)]) : Decoration.none;
    }
  },
  { decorations: (v) => v.decorations },
);
function acceptGhost(v: EditorView) {
  const text = ghostOf(v.state);
  if (!text) return false;
  replace(v.state.doc.toString() + text);
  return true;
}

const ICON = { folder: "namespace", file: "text", branch: "constant", command: "function" } as const;
async function complete(context: CompletionContext): Promise<CompletionResult | null> {
  if (!context.explicit) return null;
  const line = context.state.sliceDoc(0, context.pos);
  const plan = planCompletion(line, props.shell);
  const options: Completion[] = plan.fixed.map((label) => ({ label, type: "keyword" }));
  for (const wanted of plan.ask) {
    if (!props.session) break;
    const found = await terminalComplete(props.session, props.cwd, plan.word.text, wanted).catch(() => []);
    for (const c of found) {
      if (options.some((o) => o.label === c.text)) continue;
      options.push({ label: c.text, apply: c.kind === "folder" || c.kind === "file" ? quoteFor(props.shell, c.text) : c.text, type: ICON[c.kind] });
    }
  }
  if (context.aborted || !options.length) return null;
  return { from: plan.word.from, options, filter: false };
}
/** A single suggestion goes in at once, like in the shells. */
async function tab(v: EditorView) {
  const state = v.state;
  if (!state.selection.main.empty) return;
  const result = await complete(new CompletionContext(state, state.selection.main.head, true));
  if (v.state !== state || !result) return;
  if (result.options.length > 1) return void startCompletion(v);
  const { label, apply } = result.options[0];
  const text = typeof apply === "string" ? apply : label;
  v.dispatch({ changes: { from: result.from, to: state.selection.main.head, insert: text }, selection: { anchor: result.from + text.length }, userEvent: "input.complete" });
}

/** Position in the history while going through it with the arrows. */
let walk: { at: number; draft: string } | null = null;
function older(v: EditorView) {
  const { main } = v.state.selection;
  if (completionStatus(v.state) || v.state.doc.lineAt(main.head).number > 1) return false;
  const draft = walk?.draft ?? v.state.doc.toString();
  const at = recent.findIndex((h, i) => i > (walk?.at ?? -1) && h.startsWith(draft) && h !== v.state.doc.toString());
  if (at >= 0) {
    replace(recent[at]);
    walk = { at, draft };
  }
  return true;
}
function newer(v: EditorView) {
  if (completionStatus(v.state) || !walk || v.state.doc.lineAt(v.state.selection.main.head).number < v.state.doc.lines) return false;
  const { draft, at } = walk;
  const next = recent.findLastIndex((h, i) => i < at && h.startsWith(draft));
  replace(next >= 0 ? recent[next] : draft);
  walk = next >= 0 ? { at: next, draft } : null;
  return true;
}
function replace(text: string) {
  view?.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text }, selection: { anchor: text.length } });
}
function submit(v: EditorView) {
  if (completionStatus(v.state) === "active" && acceptCompletion(v)) return true;
  if (!props.ready) return true;
  const command = v.state.doc.toString().trimEnd();
  if (command.trim() && !/^\s/.test(command)) recent = [command, ...recent.filter((h) => h !== command)];
  replace("");
  walk = null;
  emit("submit", command);
  return true;
}
const shellKey = (data: string, always = false) => (v: EditorView) => {
  if (!always && v.state.doc.length) return false;
  emit("key", data);
  return true;
};

const searching = ref(false);
const query = ref("");
const index = ref(0);
const searchInput = ref<HTMLInputElement | null>(null);
const matches = computed(() => {
  const text = query.value.trim();
  if (!searching.value) return [];
  if (!text) return recent.slice(0, 50);
  return recent
    .map((command) => ({ command, s: command.toLowerCase().includes(text.toLowerCase()) ? 1000 : score(text, command) }))
    .filter((x) => x.s > 0)
    .sort((a, b) => b.s - a.s)
    .slice(0, 50)
    .map((x) => x.command);
});
watch(query, () => (index.value = 0));
async function search() {
  query.value = view?.state.doc.toString().split("\n")[0] ?? "";
  index.value = 0;
  searching.value = true;
  await nextTick();
  searchInput.value?.focus();
  searchInput.value?.select();
}
function pick(command: string | undefined) {
  searching.value = false;
  if (command !== undefined) replace(command);
  focus();
}
function onSearchKey(e: KeyboardEvent) {
  const n = matches.value.length;
  if (e.key === "ArrowUp" || (e.key === "r" && e.ctrlKey)) index.value = n ? (index.value + 1) % n : 0;
  else if (e.key === "ArrowDown") index.value = n ? (index.value - 1 + n) % n : 0;
  else if (e.key === "Enter") pick(matches.value[index.value]);
  else if (e.key === "Escape") pick(undefined);
  else return;
  e.preventDefault();
  e.stopPropagation();
}

const language = new Compartment();
async function loadLanguage() {
  const parser = props.shell === "powerShell" ? (await import("@codemirror/legacy-modes/mode/powershell")).powerShell : (await import("@codemirror/legacy-modes/mode/shell")).shell;
  view?.dispatch({ effects: language.reconfigure(StreamLanguage.define(parser as StreamParser<unknown>)) });
}
onMounted(() => {
  if (!box.value) return;
  view = new EditorView({
    parent: box.value,
    state: EditorState.create({
      extensions: [
        undoHistory(),
        drawSelection({ cursorBlinkRate: 0 }),
        closeBrackets(),
        autocompletion({ override: [complete], activateOnTyping: false, icons: false, aboveCursor: true }),
        ghost,
        editorLook,
        EditorView.lineWrapping,
        EditorView.contentAttributes.of({ "aria-label": t("terminal.input"), spellcheck: "false" }),
        placeholder(t("terminal.inputPlaceholder")),
        language.of([]),
        EditorView.updateListener.of((u) => {
          if (u.docChanged && walk && u.transactions.some((tr) => tr.isUserEvent("input") || tr.isUserEvent("delete"))) walk = null;
        }),
        EditorView.domEventHandlers({
          paste: (e) => {
            if (e.clipboardData?.getData("text/plain")) return false;
            // An image or files: the pane turns them into paths.
            emit("clipboard");
            return true;
          },
        }),
        Prec.highest(
          keymap.of([
            { key: "Enter", run: submit },
            { key: "Shift-Enter", run: insertNewline },
            { key: "Tab", run: (v) => (completionStatus(v.state) === "active" ? acceptCompletion(v) : (void tab(v), true)) },
            { key: "ArrowRight", run: acceptGhost },
            { key: "End", run: acceptGhost },
            { key: "ArrowUp", run: older },
            { key: "ArrowDown", run: newer },
            { key: "Ctrl-r", run: () => (void search(), true) },
            // Without a selection, as in the shell: gives up on the line, or stops the program.
            { key: "Ctrl-c", run: (v) => {
              if (!v.state.selection.main.empty) return false;
              if (v.state.doc.length) replace("");
              else emit("key", "\x03");
              return true;
            } },
            { key: "Ctrl-d", run: shellKey("\x04") },
            { key: "Ctrl-l", run: shellKey("\x0c", true) },
            { key: "Escape", run: closeCompletion },
          ]),
        ),
        keymap.of([...closeBracketsKeymap, ...historyKeymap, ...defaultKeymap]),
      ],
    }),
  });
  void loadLanguage();
  void loadHistory();
});
watch(() => props.shell, loadLanguage);
onBeforeUnmount(() => view?.destroy());

function focus() {
  view?.focus();
}
function insert(text: string) {
  if (!view) return;
  view.dispatch(view.state.replaceSelection(text));
  focus();
}
defineExpose({ focus, insert });
</script>
<template>
  <div class="relative h-9 shrink-0" data-test="terminal-input">
    <div v-if="searching" class="absolute inset-x-2 bottom-full z-30 mb-1 flex max-h-72 flex-col-reverse rounded-lg border border-line bg-raised shadow-pop" @focusout="(e) => !(e.currentTarget as HTMLElement).contains(e.relatedTarget as Node) && (searching = false)">
      <input ref="searchInput" v-model="query" type="text" role="combobox" aria-expanded="true" aria-controls="input-history" class="field m-1.5 w-auto!" :placeholder="t('terminal.historySearch')" :aria-label="t('terminal.historySearch')" spellcheck="false" @keydown="onSearchKey" />
      <ul id="input-history" role="listbox" class="flex min-h-0 flex-1 flex-col-reverse overflow-y-auto px-1.5 pt-1.5" :aria-label="t('terminal.history')">
        <li v-for="(command, i) in matches" :key="command" role="option" :aria-selected="i === index" class="truncate rounded-sm px-2 py-1 font-mono text-xs" :class="i === index && 'bg-accent-soft'" @pointermove="index = i" @mousedown.prevent="pick(command)">{{ command }}</li>
        <li v-if="!matches.length" class="px-2 py-1 text-muted">{{ t("sidebar.nothing") }}</li>
      </ul>
    </div>
    <!-- Grows over the terminal: changing the height of the terminal would make the shell draw everything again. -->
    <div class="absolute inset-x-0 bottom-0 z-10 max-h-52 min-h-9 overflow-y-auto border-t border-line bg-raised py-1 pl-1.5" :class="!ready && 'opacity-60'">
      <div ref="box" />
    </div>
  </div>
</template>
<style scoped>
:deep(.cm-editor) {
  height: auto;
  background: transparent;
}
:deep(.cm-ghost) {
  color: var(--faint);
}
</style>
