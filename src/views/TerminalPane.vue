<script setup lang="ts">
import { ArrowDown, ArrowUp, CaseSensitive, ClipboardPaste, Copy, Eraser, PanelRight, Play, RadioTower, Regex, Search, SquareTerminal, TextCursorInput, TextSelect, X } from "@lucide/vue";
import { openUrl } from "@tauri-apps/plugin-opener";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon, type ISearchOptions } from "@xterm/addon-search";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { computed, defineAsyncComponent, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, useTemplateRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import KeyBar from "@/components/KeyBar.vue";
import BlockFilter from "@/components/terminal/BlockFilter.vue";
import BlockLayer from "@/components/terminal/BlockLayer.vue";
import TerminalPanel from "@/components/terminal/TerminalPanel.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { ConnectionState } from "@/ipc/bindings/ConnectionState";
import { deviceKeys, terminalHistoryAdd, terminalPasteSecret, terminalSendSnippet } from "@/ipc/commands";
import { copyText } from "@/lib/clipboard";
import { displayCombo, isMac, isWindows } from "@/lib/combo";
import { terminalHostId } from "@/lib/containers/engine";
import type { Block } from "@/lib/blocks";
import { CommandTracker, isReply } from "@/lib/command-tracker";
import { toAppError } from "@/lib/errors";
import { drag } from "@/lib/file-drag";
import { leaves, type PaneSpec } from "@/lib/layout";
import { isAndroid, isTouch } from "@/lib/platform";
import { TouchScroll } from "@/lib/touch-scroll";
import { sequence, withModifiers, type TouchKey } from "@/lib/touch-keys";
import { bracketed } from "@/lib/terminal-paste";
import { TerminalSession } from "@/lib/terminal-session";
import { appTheme } from "@/lib/app-themes";
import { terminalTheme } from "@/lib/terminal-themes";
import { useTerminalBlocks } from "@/lib/use-terminal-blocks";
import { useTerminalLinks } from "@/lib/use-terminal-links";
import { useTerminalPaste } from "@/lib/use-terminal-paste";
import { useEntities } from "@/stores/entities";
import { useKeymap } from "@/stores/keymap";
import { usePrefs } from "@/stores/prefs";
import { useTerminals } from "@/stores/terminals";
import { useTabs, type TerminalDelivery, type TerminalPanelTab } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

/** CodeMirror is only downloaded by whoever uses the editor. */
const InputEditor = defineAsyncComponent(() => import("@/components/terminal/InputEditor.vue"));

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "terminal" }>; visible: boolean; active: boolean }>();
const prefs = usePrefs();
const tabs = useTabs();
const ui = useUi();
const entities = useEntities();
const keymap = useKeymap();
const terminals = useTerminals();
const { t } = useI18n();

type Phase = "opening" | "open" | "ended" | "failed";
const phase = ref<Phase>("opening");
const error = ref<AppError | null>(null);
const exitCode = ref<number | null>(null);
const link = ref<ConnectionState>({ state: "connecting" });
const box = ref<HTMLElement | null>(null);
const hasSelection = ref(false);
const renderer = ref<"webgl" | "dom">("dom");
/** Telnet or serial: no folder, shell or files, and what is typed is not a history of commands. */
const bare = computed(() => props.pane.source.type === "connection");
const connection = computed(() => (props.pane.source.type === "connection" ? entities.connectionById.get(props.pane.source.connectionId) : undefined));
/** The port is chosen on each computer, and may be unplugged. */
const noPort = computed(() => connection.value?.kind === "serial" && error.value?.code === "notFound");
const onlyComputer = computed(() => isAndroid && props.pane.source.type === "local");
const host = computed(() => entities.hostById.get(terminalHostId(props.pane.source) ?? ""));
const container = computed(() => (props.pane.source.type === "container" ? props.pane.source.name : null));

const p = prefs.value;
const term = new Terminal({
  allowProposedApi: true,
  convertEol: false,
  // Blinking would keep the GPU awake with the app idle.
  cursorBlink: false,
  cursorInactiveStyle: "outline",
  scrollback: p.terminalScrollback,
  fontFamily: fontStack(p.terminalFontFamily),
  fontSize: p.terminalFontSize,
  lineHeight: 1.15,
  minimumContrastRatio: 4.5,
  macOptionIsMeta: true,
  theme: terminalTheme(p.terminalTheme, prefs.theme),
  linkHandler: { activate: (e, uri) => openLink(e, uri), allowNonHttpProtocols: false },
});
const fit = new FitAddon();
const search = new SearchAddon({ highlightLimit: 500 });
let session: TerminalSession | undefined;
let webgl: WebglAddon | undefined;
let observer: ResizeObserver | undefined;
let resizeTimer: ReturnType<typeof setTimeout> | undefined;
let gone = false;

function fontStack(family: string) {
  return `"${family.replace(/["\\]/g, "")}", "JetBrains Mono", ui-monospace, Consolas, monospace`;
}
function openLink(e: MouseEvent, uri: string) {
  // A simple click places the selection; opening requires Ctrl/Cmd, and only http(s) leaves the
  // app.
  if ((!isAndroid && !(isMac ? e.metaKey : e.ctrlKey)) || !/^https?:\/\//i.test(uri)) return;
  openUrl(uri).catch(ui.fail);
}

/** WebGL only with the tab visible: the browser limits live contexts (about 16). */
function syncRenderer() {
  // Not on Android: some graphics drivers draw only half of each letter, without telling that anything failed.
  const want = !isAndroid && props.visible && prefs.value.gpuAcceleration;
  if (!want) return releaseWebgl();
  if (webgl || !term.element) return;
  try {
    const addon = new WebglAddon();
    addon.onContextLoss(() => {
      // xterm goes back to the DOM renderer by itself when the addon leaves.
      releaseWebgl();
    });
    term.loadAddon(addon);
    webgl = addon;
    renderer.value = "webgl";
  } catch {
    releaseWebgl();
  }
}
function releaseWebgl() {
  const canvases = webgl ? [...(term.element?.querySelectorAll("canvas") ?? [])] : [];
  webgl?.dispose();
  webgl = undefined;
  renderer.value = "dom";
  // Release at once, without waiting for the garbage collector.
  for (const c of canvases) c.getContext("webgl2")?.getExtension("WEBGL_lose_context")?.loseContext();
}

function refit() {
  if (!props.visible || !box.value?.clientWidth || !box.value.clientHeight) return;
  fit.fit();
}
function scheduleFit() {
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(refit, 60);
}

async function connect() {
  session?.close();
  tracker.reset();
  phase.value = "opening";
  error.value = null;
  exitCode.value = null;
  link.value = { state: "connecting" };
  const current = new TerminalSession(
    {
      opened: ({ shell, mark }) => {
        blocks.tracker.attach(mark);
        terminals.update(props.leafId, { shell, cwd: null, branch: null, running: null });
      },
      write: (data, drawn) => term.write(data, drawn),
      event: (event) => {
        if (session !== current) return;
        if (event.type === "connection") {
          link.value = event.state;
          return;
        }
        exitCode.value = event.code;
        phase.value = "ended";
        blocks.ready.value = false;
        current.close();
      },
      failed: (e) => {
        if (session !== current) return;
        error.value = toAppError(e);
        phase.value = "failed";
        current.close();
      },
    },
    { cols: term.cols, rows: term.rows },
  );
  session = current;
  try {
    await current.open(props.pane.source);
    if (session === current && phase.value === "opening") phase.value = "open";
    if (props.active) focus();
  } catch (e) {
    if (gone || session !== current) return;
    error.value = toAppError(e);
    phase.value = "failed";
    if (error.value.code === "hostKeyChanged") showKeyAlert();
  }
}
function showKeyAlert() {
  if (host.value && error.value) ui.open("hostKeyChanged", { host: host.value, error: error.value, retry: () => void connect() });
}
function reconnect() {
  if (term.buffer.active.length > 1) term.write("\r\n");
  void connect();
}

const { paste, pasteClipboard, sending } = useTerminalPaste({
  leafId: props.leafId,
  term,
  source: () => props.pane.source,
  isOpen: () => phase.value === "open",
  shell: () => live.value?.shell?.kind ?? null,
  intoEditor: (text) => {
    if (!editing.value || !editor.value) return false;
    editor.value.insert(text);
    return true;
  },
});

const live = computed(() => terminals.live.get(props.leafId));
const blocks = useTerminalBlocks({
  leafId: props.leafId,
  term,
  session: () => session?.id ?? null,
  visible: () => props.visible,
  run: runCommand,
  insert: (text) => void paste(text),
});
const { tracker: blockTracker, stamp: blockStamp, selected: selectedBlock } = blocks;
const filtering = shallowRef<Block | null>(null);
watch(blockStamp, () => {
  if (filtering.value && !blockTracker.blocks.includes(filtering.value)) filtering.value = null;
});
const links = useTerminalLinks({
  term,
  where: () => (props.pane.source.type === "local" && session?.id ? { id: session.id, cwd: live.value?.cwd ?? null } : null),
  modifier: (e) => (isMac ? e.metaKey : e.ctrlKey),
});

/** The editor needs to know when the shell waits for a command, which cmd does not tell. */
const canEdit = computed(() => {
  const kind = live.value?.shell?.kind;
  return prefs.value.terminalBlocks && !!kind && kind !== "cmd" && kind !== "other";
});
const wantsEditor = computed(() => canEdit.value && prefs.value.terminalInput && phase.value === "open");
/** Stays out of the way of a program, but not of the quick commands: each change of height makes the shell draw again. */
const EDITOR_DELAY = 700;
const editing = ref(false);
let editorTimer: ReturnType<typeof setTimeout> | undefined;
watch([wantsEditor, blocks.ready], ([wants, ready]) => {
  clearTimeout(editorTimer);
  if (wants && ready) {
    const back = !editing.value && props.active && box.value?.contains(document.activeElement);
    editing.value = true;
    if (back) void nextTick(focus);
  } else if (!wants) hideEditor();
  else {
    // A program that asks something needs the keys at once.
    if (props.active && editing.value) term.focus();
    editorTimer = setTimeout(hideEditor, EDITOR_DELAY);
  }
});
function hideEditor() {
  if (!editing.value) return;
  editing.value = false;
  if (props.active) term.focus();
}
const editor = useTemplateRef<{ focus: () => void; insert: (text: string) => void }>("editor");
/** Focus on whatever takes the typing now. */
function focus() {
  if (editing.value && blocks.ready.value && editor.value) editor.value.focus();
  else term.focus();
}
watch(editor, (now) => now && props.active && blocks.ready.value && now.focus());
/** One command. Without bracketed paste, the shell runs each line as it would if it were typed. */
function submitEditor(command: string) {
  selectedBlock.value = null;
  term.scrollToBottom();
  if (command) {
    if (term.modes.bracketedPasteMode) term.paste(bracketed(command));
    else {
      // A tab would ask the shell for suggestions.
      term.input(command.replaceAll("\t", "    ").replace(/\r?\n/g, "\r"));
      if (command.includes("\n") && !/^\s/.test(command)) void remember(command);
    }
  }
  term.input("\r");
}
const toggleInput = () => prefs.update({ terminalInput: !prefs.value.terminalInput }).catch(ui.fail);

const tabId = computed(() => tabs.tabs.find((x) => leaves(x.root).some((l) => l.id === props.leafId))?.id ?? "");
const synced = computed(() => terminals.synced.has(tabId.value));
/** Typing in this pane goes to the other terminals of the tab too. */
function broadcast(data: string) {
  if (!synced.value || !props.active || isReply(data)) return;
  const tab = tabs.tabs.find((x) => x.id === tabId.value);
  for (const l of tab ? leaves(tab.root) : []) if (l.id !== props.leafId) tabs.hooks.get(l.id)?.type?.(data);
}
async function copySelection() {
  if (term.hasSelection()) await copyText(term.getSelection());
}
function onPaste(e: ClipboardEvent) {
  e.preventDefault();
  e.stopPropagation();
  const text = e.clipboardData?.getData("text/plain");
  // Without text there may be an image or files, which only the core can read.
  void (text ? paste(text) : pasteClipboard());
}
term.attachCustomKeyEventHandler((e) => {
  if (e.type !== "keydown") return true;
  const key = e.key.toLowerCase();
  const clip = isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && e.shiftKey;
  // On Windows terminals paste with Ctrl+V; elsewhere it belongs to the program.
  const ctrlV = isWindows && e.ctrlKey && !e.shiftKey && !e.altKey && key === "v";
  if (ctrlV || (clip && key === "v") || (e.shiftKey && key === "insert")) {
    e.preventDefault();
    void pasteClipboard();
    return false;
  }
  if (clip && key === "c") {
    e.preventDefault();
    void copySelection();
    return false;
  }
  // Xterm sends the same as Enter. Ctrl+J is the line break of the programs that edit several lines, and bash treats it as
  // Enter; PowerShell does something else with it, but does not turn on bracketed paste.
  if (e.key === "Enter" && e.shiftKey && !e.ctrlKey && !e.altKey && !e.isComposing && phase.value === "open" && term.modes.bracketedPasteMode) {
    e.preventDefault();
    term.input("\n");
    return false;
  }
  if (e.key === "Escape" && selectedBlock.value) {
    selectedBlock.value = null;
    return false;
  }
  // With the editor on, what is typed over the output belongs to the next command.
  if (editing.value && blocks.ready.value && editor.value && !e.ctrlKey && !e.metaKey && !e.altKey && !e.isComposing && e.key.length === 1) {
    e.preventDefault();
    editor.value.insert(e.key);
    return false;
  }
  if (e.key === "Enter" && (phase.value === "ended" || phase.value === "failed")) {
    e.preventDefault();
    reconnect();
    return false;
  }
  return true;
});

/** Ctrl and Alt of the bar over the keyboard of a phone wait for the next key. */
const held = ref({ ctrl: false, alt: false });
const inEditor = () => editing.value && blocks.ready.value;
const toEditor = (key: { key: string; code: string }, mods = held.value) =>
  document.activeElement?.dispatchEvent(new KeyboardEvent("keydown", { key: key.key, code: key.code, ctrlKey: mods.ctrl, altKey: mods.alt, bubbles: true, cancelable: true }));
function pressKey(key: TouchKey) {
  const mods = held.value;
  held.value = { ctrl: false, alt: false };
  if (!inEditor()) return term.input(sequence(key.key, mods, term.modes.applicationCursorKeysMode));
  if (key.key.length === 1 && !mods.ctrl && !mods.alt) editor.value?.insert(key.key);
  else toEditor(key, mods);
}
/** The keyboard of the phone writes in the editor without saying which key it was. */
function onBeforeInput(e: InputEvent) {
  if (!inEditor() || !(held.value.ctrl || held.value.alt) || e.data?.length !== 1) return;
  e.preventDefault();
  toEditor({ key: e.data, code: /[a-z]/i.test(e.data) ? `Key${e.data.toUpperCase()}` : "" });
  held.value = { ctrl: false, alt: false };
}
const screenBox = () => term.element?.querySelector(".xterm-screen");
const cellHeight = () => (screenBox()?.getBoundingClientRect().height ?? 0) / term.rows;
/** Programs that follow the mouse go down about three lines with each turn of the wheel. */
const swipeStep = () => cellHeight() * (term.modes.mouseTrackingMode === "none" ? 1 : 3);
const swipe = new TouchScroll(swipeStep, (lines, { clientX, clientY }) => {
  if (term.buffer.active.type === "normal" && term.modes.mouseTrackingMode === "none") return term.scrollLines(lines);
  // A program with the whole screen gets the wheel, or the arrows, as the terminal decides.
  const wheel = { deltaMode: WheelEvent.DOM_DELTA_LINE, deltaY: Math.sign(lines), clientX, clientY, bubbles: true, cancelable: true };
  for (let i = 0; i < Math.abs(lines); i++) screenBox()?.dispatchEvent(new WheelEvent("wheel", wheel));
});
const swiping = (call: "down" | "move" | "up") => (e: PointerEvent) => {
  if (isTouch(e)) swipe[call](e);
};
const rawKeys = (raw: boolean, show = false) => isAndroid && void deviceKeys(raw, show).catch(() => undefined);
function showKeyboard() {
  focus();
  rawKeys(true, true);
}

const finding = ref(false);
const query = ref("");
const caseSensitive = ref(false);
const regex = ref(false);
const matches = shallowRef<{ index: number; count: number }>({ index: -1, count: 0 });
const findInput = ref<HTMLInputElement | null>(null);
function findOptions(): ISearchOptions {
  // Only a terminal that follows an app theme takes the colours of the current match from it.
  const own = prefs.value.terminalTheme === "hostdeck" ? appTheme(prefs.theme)?.terminal : undefined;
  return {
    caseSensitive: caseSensitive.value,
    regex: regex.value,
    decorations: { matchBackground: "#7a5a16", matchOverviewRuler: "#d98a12", activeMatchBackground: own?.selectionBackground ?? "#1f7a6d", activeMatchColorOverviewRuler: own?.cursor ?? "#4dbdab" },
  };
}
function find(back = false, incremental = false) {
  if (!query.value) {
    search.clearDecorations();
    matches.value = { index: -1, count: 0 };
    return;
  }
  try {
    if (back) search.findPrevious(query.value, findOptions());
    else search.findNext(query.value, { ...findOptions(), incremental });
  } catch {
    // Regular expression still incomplete.
    matches.value = { index: -1, count: 0 };
  }
}
watch([query, caseSensitive, regex], () => find(false, true));
async function openFind() {
  finding.value = true;
  await nextTick();
  findInput.value?.focus();
  findInput.value?.select();
}
function closeFind() {
  finding.value = false;
  search.clearDecorations();
  focus();
}

const PANEL = "ui.terminalPanel";
const panel = ref<TerminalPanelTab | null>(null);
const lastPanel = (): TerminalPanelTab => {
  const saved = localStorage.getItem(PANEL);
  return saved === "keys" || saved === "history" || saved === "blocks" || saved === "themes" ? saved : "snippets";
};
function openPanel(tab: TerminalPanelTab | null) {
  if (bare.value && (tab === "history" || tab === "blocks")) tab = "snippets";
  panel.value = tab;
  if (tab) localStorage.setItem(PANEL, tab);
  else focus();
}

/** Changes on each command, to refresh an open history. */
const historyStamp = ref(0);
const hostId = computed(() => (props.pane.source.type === "ssh" ? props.pane.source.hostId : null));
async function remember(command: string) {
  // The history is by host, and what runs in a container is of no use there.
  if (!prefs.value.terminalHistory || bare.value || container.value !== null) return;
  // The history is a convenience: failing to write it must not get in the way of the terminal.
  await terminalHistoryAdd(hostId.value, command).catch(() => undefined);
  historyStamp.value++;
}
const tracker = new CommandTracker(term, (command) => void remember(command));
/** Types and sends a command chosen in the panel. */
function runCommand(text: string) {
  if (!text || phase.value !== "open") return;
  term.paste(text);
  term.input("\r");
  focus();
}

/** Text with secrets: the core writes it, and the line stays out of the history. */
async function deliver(item: TerminalDelivery) {
  if (phase.value !== "open" || !session) return;
  const marked = term.modes.bracketedPasteMode;
  const submit = item.type === "snippet" && item.submit;
  if (!submit) tracker.hide();
  term.focus();
  try {
    await session.deliver((id) => (item.type === "secret" ? terminalPasteSecret(id, item.secretId, marked) : terminalSendSnippet(id, item.call, marked, submit)));
    if (submit) tracker.reset();
  } catch (e) {
    const { code } = toAppError(e);
    if (code === "invalidInput") ui.toast("error", t("terminal.linesTitle"), t("terminal.linesBody"));
    else if (code === "notFound") ui.toast("error", t("secret.missing"), t("secret.missingBody"));
    else ui.fail(e);
  }
}

/** Block under the pointer when the menu opened. */
const pointed = shallowRef<Block | null>(null);
function onMenu(e: MouseEvent) {
  const screen = term.element?.querySelector(".xterm-screen")?.getBoundingClientRect();
  // A finger cannot drag over the text: holding a line chooses it, to be copied.
  if (isAndroid && screen && !term.hasSelection()) {
    const line = term.buffer.active.viewportY + Math.floor(((e.clientY - screen.top) / screen.height) * term.rows);
    term.selectLines(line, line);
  }
  if (!screen || term.buffer.active.type === "alternate") return (pointed.value = null);
  return (pointed.value = blockTracker.at(term.buffer.active.viewportY + Math.floor(((e.clientY - screen.top) / screen.height) * term.rows)));
}
const blockMenu = computed((): MenuItem[] => {
  const block = pointed.value;
  if (!block) return [];
  return [
    { separator: true },
    { label: t("blocks.copyCommand"), icon: SquareTerminal, run: () => void copyText(block.command) },
    { label: t("blocks.copyOutput"), icon: Copy, shortcut: displayCombo(keymap.combos.copyOutput), run: () => void blocks.copyOutput(block) },
    { label: t("blocks.again"), icon: Play, disabled: !block.command, run: () => blocks.again(block) },
  ];
});
const menu = computed((): MenuItem[] => [
  { label: t("common.copy"), icon: Copy, shortcut: displayCombo(isMac ? "Mod+C" : "Mod+Shift+C"), disabled: !hasSelection.value, run: () => void copySelection() },
  { label: t("terminal.paste"), icon: ClipboardPaste, shortcut: displayCombo(isMac || isWindows ? "Mod+V" : "Mod+Shift+V"), run: () => void pasteClipboard() },
  { label: t("common.selectAll"), icon: TextSelect, run: () => term.selectAll() },
  ...blockMenu.value,
  { separator: true },
  { label: t("terminal.find"), icon: Search, shortcut: displayCombo(keymap.combos.find), run: () => void openFind() },
  { label: t("terminal.clear"), icon: Eraser, run: () => term.clear() },
]);

const off = tabs.register(props.leafId, {
  focus,
  find: () => void openFind(),
  insert: (text) => void paste(text),
  deliver: (item) => void deliver(item),
  panel: (tab) => openPanel(panel.value === tab ? null : tab),
  type: (data) => {
    // A paste only comes marked for the programs that asked for it.
    // eslint-disable-next-line no-control-regex
    if (phase.value === "open") term.input(term.modes.bracketedPasteMode ? data : data.replace(/\x1b\[20[01]~/g, ""), true);
  },
  block: blocks.act,
  // Opens again where it was. The folder told by a host is not proof of anything, so it stays out.
  snapshot: () => {
    const { source } = props.pane;
    return source.type === "local" && live.value?.cwd ? { ...props.pane, source: { ...source, cwd: live.value.cwd } } : props.pane;
  },
});

watch(() => props.visible, async (visible) => {
  if (!visible) return syncRenderer();
  terminals.update(props.leafId, { attention: null });
  await nextTick();
  syncRenderer();
  refit();
});
watch(() => prefs.value, (v) => {
  term.options.fontFamily = fontStack(v.terminalFontFamily);
  term.options.fontSize = v.terminalFontSize;
  term.options.scrollback = v.terminalScrollback;
  syncRenderer();
  scheduleFit();
});
watch([() => prefs.value.terminalTheme, () => prefs.theme], ([name, app]) => (term.options.theme = terminalTheme(name, app)));

onMounted(async () => {
  // Without the font ready, xterm measures the wrong cell.
  await document.fonts.load(`${p.terminalFontSize}px "${p.terminalFontFamily.replace(/["\\]/g, "")}"`).catch(() => []);
  if (gone || !box.value) return;
  term.loadAddon(fit);
  term.loadAddon(search);
  term.loadAddon(new WebLinksAddon((e, uri) => openLink(e, uri)));
  term.open(box.value);
  box.value.addEventListener("paste", onPaste, { capture: true });
  search.onDidChangeResults((r) => (matches.value = { index: r.resultIndex, count: r.resultCount }));
  term.onSelectionChange(() => (hasSelection.value = term.hasSelection()));
  term.onData((typed) => {
    const data = withModifiers(typed, held.value);
    if (data !== typed) held.value = { ctrl: false, alt: false };
    tracker.input(data);
    session?.write(data);
    broadcast(data);
  });
  term.onResize((size) => session?.resize(size));
  syncRenderer();
  refit();
  observer = new ResizeObserver(scheduleFit);
  observer.observe(box.value);
  if (props.active) focus();
  await connect();
});
onBeforeUnmount(() => {
  gone = true;
  off();
  clearTimeout(resizeTimer);
  clearTimeout(editorTimer);
  links.dispose();
  blockTracker.dispose();
  terminals.forget(props.leafId);
  observer?.disconnect();
  swipe.stop();
  box.value?.removeEventListener("paste", onPaste, { capture: true });
  session?.close();
  session = undefined;
  releaseWebgl();
  tracker.dispose();
  term.dispose();
});
</script>
<template>
  <div class="relative flex h-full flex-col" :data-drop-panel="leafId" @beforeinput.capture="onBeforeInput" @focusin="rawKeys(true)" @focusout="rawKeys(false)" :data-renderer="renderer" :style="{ background: terminalTheme(prefs.value.terminalTheme, prefs.theme).background }">
    <Teleport defer :to="`#pane-tools-${leafId}`">
      <IconButton v-if="canEdit" :icon="TextCursorInput" :size="14" :label="t('terminal.inputToggle')" :combo="displayCombo(keymap.combos.toggleInput)" :on="prefs.value.terminalInput" @click="toggleInput" />
      <IconButton :icon="Search" :size="14" :label="t('terminal.find')" :combo="displayCombo(keymap.combos.find)" :on="finding" @click="finding ? closeFind() : openFind()" />
      <IconButton :icon="PanelRight" :size="14" :label="t('terminal.panel')" :combo="displayCombo(keymap.combos.terminalSnippets)" :on="panel !== null" @click="openPanel(panel ? null : lastPanel())" />
    </Teleport>
    <div v-if="link.state === 'reconnecting'" role="status" class="flex items-center gap-2 border-b border-line bg-panel px-3 py-1.5"><UiSpinner />{{ t("terminal.reconnecting", { n: link.attempt }) }}</div>
    <div v-if="synced" role="status" class="flex items-center gap-2 border-b border-line bg-prod-soft px-3 py-1 text-xs text-prod">
      <RadioTower :size="13" aria-hidden="true" /><span class="flex-1">{{ t("terminal.synced") }}</span>
      <button type="button" class="btn btn-quiet h-6! text-xs" @click="terminals.synced.delete(tabId)">{{ t("terminal.syncStop") }}</button>
    </div>
    <div class="flex min-h-0 flex-1">
      <UiContextMenu :items="menu">
        <div class="relative min-h-0 min-w-0 flex-1 py-1 pl-2.5" @contextmenu.capture="onMenu">
          <!-- Isolated: xterm raises its own layers, which would take the clicks of what is drawn over it. -->
          <div ref="box" class="isolate h-full touch-none" @pointerdown.capture="swiping('down')($event)" @pointermove.capture="swiping('move')($event)" @pointerup.capture="swiping('up')($event)" @pointercancel="swipe.cancel()" />
          <BlockLayer
            :term="term"
            :tracker="blockTracker"
            :stamp="blockStamp"
            :selected="selectedBlock"
            :visible="visible"
            @select="selectedBlock = $event"
            @output="blocks.copyOutput"
            @again="blocks.again"
            @filter="filtering = $event"
            @scroll="blocks.scrollTo"
          />
          <BlockFilter v-if="filtering" :block="filtering" :tracker="blockTracker" :stamp="blockStamp" @close="((filtering = null), focus())" @row="term.scrollToLine($event)" />
          <form v-if="finding" class="absolute right-4 top-2 z-10 flex items-center gap-0.5 rounded-lg border border-line bg-raised p-1 shadow-pop" @submit.prevent="find()" @contextmenu.stop>
            <input ref="findInput" v-model="query" type="text" class="field w-48" :placeholder="t('terminal.findPlaceholder')" :aria-label="t('terminal.find')" spellcheck="false" @keydown.esc.stop="closeFind" @keydown.shift.enter.prevent="find(true)" />
            <span class="min-w-14 px-1.5 text-center text-xs tabular-nums text-muted" aria-live="polite">{{ query ? `${matches.index + 1}/${matches.count}` : "" }}</span>
            <IconButton :icon="CaseSensitive" :label="t('terminal.caseSensitive')" :aria-pressed="caseSensitive" @click="caseSensitive = !caseSensitive" />
            <IconButton :icon="Regex" :label="t('terminal.regex')" :aria-pressed="regex" @click="regex = !regex" />
            <IconButton :icon="ArrowUp" :label="t('terminal.previous')" @click="find(true)" />
            <IconButton :icon="ArrowDown" :label="t('terminal.next')" @click="find()" />
            <IconButton :icon="X" :label="t('common.close')" @click="closeFind" />
          </form>
          <div v-if="phase === 'opening'" role="status" class="pointer-events-none absolute inset-x-0 bottom-3 grid place-items-center">
            <span class="flex items-center gap-2 rounded-md border border-line bg-raised px-3 py-1.5"><UiSpinner />{{ t("terminal.opening", { name: container ?? host?.name ?? connection?.name ?? t("terminal.local") }) }}</span>
          </div>
          <div v-if="sending" role="status" class="pointer-events-none absolute inset-x-0 bottom-3 grid place-items-center">
            <span class="flex items-center gap-2 rounded-md border border-line bg-raised px-3 py-1.5"><UiSpinner />{{ t("terminal.sendingFiles", { n: sending, name: host?.name ?? "" }, sending) }}</span>
          </div>
          <div v-if="drag.overPanel === leafId" class="pointer-events-none absolute inset-1 rounded-md shadow-[inset_0_0_0_2px_var(--accent)]" data-test="terminal-drop" />
        </div>
      </UiContextMenu>
      <TerminalPanel v-if="panel" :tab="panel" :bare="bare" :host-id="hostId" :only-all="container !== null" :stamp="historyStamp" :disabled="phase !== 'open'" :tracker="blockTracker" :blocks="blockStamp" @scroll="blocks.scrollTo" @output="blocks.copyOutput" @update:tab="openPanel" @close="openPanel(null)" @insert="paste" @run="runCommand" @deliver="deliver" />
    </div>
    <InputEditor v-if="editing" ref="editor" :session="session?.id ?? null" :cwd="live?.cwd ?? null" :shell="live?.shell?.kind ?? 'other'" :ready="blocks.ready.value" @submit="submitEditor" @key="term.input($event)" @clipboard="pasteClipboard" />
    <KeyBar v-if="isAndroid && phase === 'open'" v-model="held" @key="pressKey" @keyboard="showKeyboard" />
    <div v-if="phase === 'failed' && error" class="border-t border-line bg-bg p-3">
      <UiError :error="error" :title="onlyComputer ? t('device.computerOnly') : noPort ? t('remote.connection.noPort') : undefined" :action="onlyComputer ? t('device.computerOnlyBody') : noPort ? t('remote.connection.noPortBody') : undefined" inline @retry="reconnect">
        <button v-if="error.code === 'hostKeyChanged'" type="button" class="btn" @click="showKeyAlert">{{ t("hostKey.review") }}</button>
        <button v-if="host" type="button" class="btn" @click="ui.open('host', { value: host })">{{ t("host.edit") }}</button>
        <button v-if="connection" type="button" class="btn" @click="ui.open('terminalConnection', { value: connection, onSaved: reconnect })">{{ t(noPort ? "remote.connection.choosePort" : "remote.connection.edit") }}</button>
      </UiError>
    </div>
    <div v-if="phase === 'ended'" role="status" class="flex items-center gap-2 border-t border-line bg-panel px-3 py-1.5">
      <span class="flex-1">{{ exitCode === null ? t("terminal.ended") : t("terminal.endedCode", { code: exitCode }) }}</span>
      <button type="button" class="btn" @click="tabs.closeLeaf(leafId)">{{ t("common.close") }}</button>
      <button type="button" class="btn btn-primary" @click="reconnect">{{ t("terminal.reconnect") }}</button>
    </div>
  </div>
</template>
