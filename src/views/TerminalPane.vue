<script setup lang="ts">
import { ArrowDown, ArrowUp, CaseSensitive, ClipboardPaste, Copy, Eraser, PanelRight, Regex, Search, TextSelect, X } from "@lucide/vue";
import { openUrl } from "@tauri-apps/plugin-opener";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon, type ISearchOptions } from "@xterm/addon-search";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import TerminalPanel from "@/components/terminal/TerminalPanel.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { ConnectionState } from "@/ipc/bindings/ConnectionState";
import { terminalHistoryAdd, terminalPasteSecret, terminalSendSnippet } from "@/ipc/commands";
import { copyText, pasteText } from "@/lib/clipboard";
import { displayCombo, isMac } from "@/lib/combo";
import { CommandTracker } from "@/lib/command-tracker";
import { toAppError } from "@/lib/errors";
import type { PaneSpec } from "@/lib/layout";
import { TerminalSession } from "@/lib/terminal-session";
import { appTheme } from "@/lib/app-themes";
import { terminalTheme } from "@/lib/terminal-themes";
import { useEntities } from "@/stores/entities";
import { useKeymap } from "@/stores/keymap";
import { usePrefs } from "@/stores/prefs";
import { useTabs, type TerminalDelivery, type TerminalPanelTab } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "terminal" }>; visible: boolean; active: boolean }>();
const prefs = usePrefs();
const tabs = useTabs();
const ui = useUi();
const entities = useEntities();
const keymap = useKeymap();
const { t } = useI18n();

type Phase = "opening" | "open" | "ended" | "failed";
const phase = ref<Phase>("opening");
const error = ref<AppError | null>(null);
const exitCode = ref<number | null>(null);
const link = ref<ConnectionState>({ state: "connecting" });
const box = ref<HTMLElement | null>(null);
const hasSelection = ref(false);
const renderer = ref<"webgl" | "dom">("dom");
const host = computed(() => (props.pane.source.type === "ssh" ? entities.hostById.get(props.pane.source.hostId) : undefined));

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
  if (!(isMac ? e.metaKey : e.ctrlKey) || !/^https?:\/\//i.test(uri)) return;
  openUrl(uri).catch(ui.fail);
}

/** WebGL only with the tab visible: the browser limits live contexts (about 16). */
function syncRenderer() {
  const want = props.visible && prefs.value.gpuAcceleration;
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
      write: (data, drawn) => term.write(data, drawn),
      event: (event) => {
        if (session !== current) return;
        if (event.type === "connection") {
          link.value = event.state;
          return;
        }
        exitCode.value = event.code;
        phase.value = "ended";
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
    if (props.active) term.focus();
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

async function paste(text: string) {
  if (!text || phase.value !== "open") return;
  const lines = text.replace(/\r?\n$/, "").split(/\r?\n/);
  if (lines.length > 1 || /[\r\n]$/.test(text)) {
    const shown = lines.slice(0, 12);
    const ok = await ui.confirm({
      title: t("terminal.pasteTitle", { n: lines.length }, lines.length),
      body: t("terminal.pasteBody"),
      items: lines.length > 12 ? [...shown, t("terminal.pasteMore", { n: lines.length - 12 })] : shown,
      confirmLabel: t("terminal.paste"),
    });
    if (!ok) return term.focus();
  }
  term.paste(text);
  term.focus();
}
const pasteClipboard = () => pasteText().then(paste).catch(() => undefined);
async function copySelection() {
  if (term.hasSelection()) await copyText(term.getSelection());
}
function onPaste(e: ClipboardEvent) {
  e.preventDefault();
  e.stopPropagation();
  void paste(e.clipboardData?.getData("text/plain") ?? "");
}
term.attachCustomKeyEventHandler((e) => {
  if (e.type !== "keydown") return true;
  const key = e.key.toLowerCase();
  const clip = isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && e.shiftKey;
  if ((clip && key === "v") || (e.shiftKey && key === "insert")) {
    e.preventDefault();
    void pasteClipboard();
    return false;
  }
  if (clip && key === "c") {
    e.preventDefault();
    void copySelection();
    return false;
  }
  if (e.key === "Enter" && (phase.value === "ended" || phase.value === "failed")) {
    e.preventDefault();
    reconnect();
    return false;
  }
  return true;
});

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
  term.focus();
}

const PANEL = "ui.terminalPanel";
const panel = ref<TerminalPanelTab | null>(null);
const lastPanel = (): TerminalPanelTab => {
  const saved = localStorage.getItem(PANEL);
  return saved === "keys" || saved === "history" || saved === "themes" ? saved : "snippets";
};
function openPanel(tab: TerminalPanelTab | null) {
  panel.value = tab;
  if (tab) localStorage.setItem(PANEL, tab);
  else term.focus();
}

/** Changes on each command, to refresh an open history. */
const historyStamp = ref(0);
const hostId = computed(() => (props.pane.source.type === "ssh" ? props.pane.source.hostId : null));
async function remember(command: string) {
  if (!prefs.value.terminalHistory) return;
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
  term.focus();
}

/** Text with secrets: the core writes it, and the line stays out of the history. */
async function deliver(item: TerminalDelivery) {
  if (phase.value !== "open" || !session) return;
  const bracketed = term.modes.bracketedPasteMode;
  const local = props.pane.source.type === "local";
  const submit = item.type === "snippet" && item.submit;
  if (!submit) tracker.hide();
  term.focus();
  try {
    await session.deliver((id) => (item.type === "secret" ? terminalPasteSecret(id, item.secretId, bracketed) : terminalSendSnippet(id, item.call, bracketed, local, submit)));
    if (submit) tracker.reset();
  } catch (e) {
    const { code } = toAppError(e);
    if (code === "invalidInput") ui.toast("error", t("terminal.linesTitle"), t("terminal.linesBody"));
    else if (code === "notFound") ui.toast("error", t("secret.missing"), t("secret.missingBody"));
    else ui.fail(e);
  }
}

const menu = computed((): MenuItem[] => [
  { label: t("common.copy"), icon: Copy, shortcut: displayCombo(isMac ? "Mod+C" : "Mod+Shift+C"), disabled: !hasSelection.value, run: () => void copySelection() },
  { label: t("terminal.paste"), icon: ClipboardPaste, shortcut: displayCombo(isMac ? "Mod+V" : "Mod+Shift+V"), run: () => void pasteClipboard() },
  { label: t("common.selectAll"), icon: TextSelect, run: () => term.selectAll() },
  { separator: true },
  { label: t("terminal.find"), icon: Search, shortcut: displayCombo(keymap.combos.find), run: () => void openFind() },
  { label: t("terminal.clear"), icon: Eraser, run: () => term.clear() },
]);

const off = tabs.register(props.leafId, {
  focus: () => term.focus(),
  find: () => void openFind(),
  insert: (text) => void paste(text),
  deliver: (item) => void deliver(item),
  panel: (tab) => openPanel(panel.value === tab ? null : tab),
  snapshot: () => props.pane,
});

watch(() => props.visible, async (visible) => {
  if (!visible) return syncRenderer();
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
  term.onData((data) => {
    tracker.input(data);
    session?.write(data);
  });
  term.onResize((size) => session?.resize(size));
  syncRenderer();
  refit();
  observer = new ResizeObserver(scheduleFit);
  observer.observe(box.value);
  if (props.active) term.focus();
  await connect();
});
onBeforeUnmount(() => {
  gone = true;
  off();
  clearTimeout(resizeTimer);
  observer?.disconnect();
  box.value?.removeEventListener("paste", onPaste, { capture: true });
  session?.close();
  session = undefined;
  releaseWebgl();
  tracker.dispose();
  term.dispose();
});
</script>
<template>
  <div class="flex h-full flex-col" :data-renderer="renderer" :style="{ background: terminalTheme(prefs.value.terminalTheme, prefs.theme).background }">
    <Teleport defer :to="`#pane-tools-${leafId}`">
      <IconButton :icon="Search" :size="14" :label="t('terminal.find')" :combo="displayCombo(keymap.combos.find)" :on="finding" @click="finding ? closeFind() : openFind()" />
      <IconButton :icon="PanelRight" :size="14" :label="t('terminal.panel')" :combo="displayCombo(keymap.combos.terminalSnippets)" :on="panel !== null" @click="openPanel(panel ? null : lastPanel())" />
    </Teleport>
    <div v-if="link.state === 'reconnecting'" role="status" class="flex items-center gap-2 border-b border-line bg-panel px-3 py-1.5"><UiSpinner />{{ t("terminal.reconnecting", { n: link.attempt }) }}</div>
    <div class="flex min-h-0 flex-1">
      <UiContextMenu :items="menu">
        <div class="relative min-h-0 min-w-0 flex-1 py-1 pl-2.5">
          <div ref="box" class="h-full" />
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
            <span class="flex items-center gap-2 rounded-md border border-line bg-raised px-3 py-1.5"><UiSpinner />{{ t("terminal.opening", { name: host?.name ?? t("terminal.local") }) }}</span>
          </div>
        </div>
      </UiContextMenu>
      <TerminalPanel v-if="panel" :tab="panel" :host-id="hostId" :stamp="historyStamp" :disabled="phase !== 'open'" @update:tab="openPanel" @close="openPanel(null)" @insert="paste" @run="runCommand" @deliver="deliver" />
    </div>
    <div v-if="phase === 'failed' && error" class="border-t border-line bg-bg p-3">
      <UiError :error="error" inline @retry="reconnect">
        <button v-if="error.code === 'hostKeyChanged'" type="button" class="btn" @click="showKeyAlert">{{ t("hostKey.review") }}</button>
        <button v-if="host" type="button" class="btn" @click="ui.open('host', { value: host })">{{ t("host.edit") }}</button>
      </UiError>
    </div>
    <div v-if="phase === 'ended'" role="status" class="flex items-center gap-2 border-t border-line bg-panel px-3 py-1.5">
      <span class="flex-1">{{ exitCode === null ? t("terminal.ended") : t("terminal.endedCode", { code: exitCode }) }}</span>
      <button type="button" class="btn" @click="tabs.closeLeaf(leafId)">{{ t("common.close") }}</button>
      <button type="button" class="btn btn-primary" @click="reconnect">{{ t("terminal.reconnect") }}</button>
    </div>
  </div>
</template>
