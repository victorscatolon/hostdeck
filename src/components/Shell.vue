<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, watch } from "vue";
import { openLocalTerminal, toggleSyncInput } from "@/lib/actions";
import { newRequest } from "@/lib/api/collections/actions";
import { comboFromEvent } from "@/lib/combo";
import { newHost } from "@/lib/defaults";
import { compact, isAndroid } from "@/lib/platform";
import { newNote, openDaily, openGraph, searchNotes } from "@/lib/notes/actions";
import { useConnections } from "@/stores/connections";
import { useMcp } from "@/stores/mcp";
import { useKeymap, type ActionId } from "@/stores/keymap";
import { usePrefs } from "@/stores/prefs";
import { useTabs, type BlockAction } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";
import CommandPalette from "./CommandPalette.vue";
import CompactBar from "./CompactBar.vue";
import NotesSidebar from "./notes/NotesSidebar.vue";
import NavRail from "./NavRail.vue";
import PaneArea from "./PaneArea.vue";
import Sidebar from "./Sidebar.vue";
import StatusBar from "./StatusBar.vue";
import TabBar from "./TabBar.vue";
import TransferDock from "./TransferDock.vue";

const ui = useUi();
const tabs = useTabs();
const keymap = useKeymap();
const vault = useVault();
const connections = useConnections();
const mcp = useMcp();

const prefs = usePrefs();
const BLOCK_ACTIONS = new Set<ActionId>(["blockPrevious", "blockNext", "copyOutput", "bookmarkBlock"]);
const block = (action: BlockAction) => tabs.hooks.get(tabs.active.activeLeaf)?.block?.(action) ?? false;

const run: Record<ActionId, () => unknown> = {
  palette: () => ui.togglePalette(),
  toggleSidebar: ui.toggleSidebar,
  focusSearch: async () => {
    ui.showSidebar("hosts");
    await nextTick();
    document.getElementById("sidebar-search")?.focus();
  },
  openDeck: () => tabs.openSingleton("deck"),
  newHost: () => ui.open("host", { value: newHost() }),
  localTerminal: () => (isAndroid ? undefined : openLocalTerminal()),
  terminals: () => tabs.openSingleton("terminals"),
  reopenTab: () => tabs.reopen(),
  closePane: () => tabs.closeLeaf(tabs.active.activeLeaf),
  splitRight: () => tabs.duplicate(tabs.active.activeLeaf, "row"),
  splitDown: () => tabs.duplicate(tabs.active.activeLeaf, "col"),
  nextTab: () => tabs.cycle(1),
  previousTab: () => tabs.cycle(-1),
  paneLeft: () => tabs.focusNeighbor("left"),
  paneRight: () => tabs.focusNeighbor("right"),
  paneUp: () => tabs.focusNeighbor("up"),
  paneDown: () => tabs.focusNeighbor("down"),
  find: () => tabs.hooks.get(tabs.active.activeLeaf)?.find?.(),
  terminalSnippets: () => tabs.hooks.get(tabs.active.activeLeaf)?.panel?.("snippets"),
  terminalHistory: () => tabs.hooks.get(tabs.active.activeLeaf)?.panel?.("history"),
  blockPrevious: () => block("previous"),
  blockNext: () => block("next"),
  copyOutput: () => block("copyOutput"),
  bookmarkBlock: () => block("bookmark"),
  toggleInput: () => prefs.update({ terminalInput: !prefs.value.terminalInput }).catch(ui.fail),
  syncInput: toggleSyncInput,
  newNote: () => newNote(),
  quickNote: () => ui.togglePalette("notes"),
  dailyNote: () => openDaily(),
  noteGraph: () => openGraph(),
  toggleNoteMode: () => tabs.hooks.get(tabs.active.activeLeaf)?.toggleMode?.(),
  toggleInspector: () => tabs.hooks.get(tabs.active.activeLeaf)?.inspect?.(),
  searchNotes: () => searchNotes(),
  newRequest: () => newRequest(),
  openApis: () => tabs.openSingleton("apis"),
  toggleTransfers: () => (ui.dockOpen = !ui.dockOpen),
  openSettings: () => tabs.openSingleton("settings"),
  lock: () => vault.lock(),
};

/** In the capture phase, so that it also works when the focus is in the terminal or the editor. */
function onKey(e: KeyboardEvent) {
  if (!vault.ready || e.isComposing) return;
  if (e.target instanceof Element && e.target.closest("[data-capture-keys]")) return;
  const combo = comboFromEvent(e);
  if (!combo) return;
  // Combinations the focused element uses for something else at the moment.
  if (e.target instanceof Element && e.target.closest(`[data-keep-keys~="${CSS.escape(combo)}"]`)) return;
  const action = keymap.actionFor.get(combo);
  const index = /^Mod\+([1-9])$/.exec(combo);
  if (!action && !index) return;
  const blocked = ui.dialogs.length > 0 || connections.questions.length > 0 || !!mcp.question;
  if (blocked || (ui.paletteOpen && action !== "palette" && action !== "quickNote")) return;
  const result = action && run[action]();
  // Without blocks to act on, the keys belong to the program in the terminal.
  if (result === false && action && BLOCK_ACTIONS.has(action)) return;
  e.preventDefault();
  e.stopPropagation();
  if (index && !action) tabs.selectIndex(Number(index[1]) - 1);
}
/** What was chosen in the drawer is under it. */
const CHOOSES = new Set(["open", "openSingleton", "activate", "focusLeaf"]);
tabs.$onAction(({ name, after }) => {
  if (CHOOSES.has(name)) after(() => (ui.drawer = false));
});
watch(() => [ui.dialogs.length, ui.paletteOpen], () => (ui.drawer = false));

onMounted(() => addEventListener("keydown", onKey, { capture: true }));
onBeforeUnmount(() => removeEventListener("keydown", onKey, { capture: true }));
</script>
<template>
  <div class="grid h-full" :class="compact ? 'grid-cols-[minmax(0,1fr)] grid-rows-[minmax(0,1fr)]' : 'grid-cols-[44px_auto_minmax(0,1fr)] grid-rows-[minmax(0,1fr)_auto]'">
    <div v-if="compact && ui.drawer" class="fixed inset-0 z-40 bg-scrim" data-test="drawer-scrim" @click="ui.drawer = false" />
    <!-- Beside the content, its parts are cells of the grid; on a narrow screen it comes over everything. -->
    <div
      v-show="!compact || ui.drawer"
      :class="compact ? 'fixed inset-y-0 left-0 z-40 grid w-[min(88vw,360px)] grid-cols-[48px_minmax(0,1fr)] grid-rows-[minmax(0,1fr)_auto] bg-panel shadow-pop' : 'contents'"
      data-test="drawer"
    >
      <NavRail />
      <Sidebar v-if="ui.sidebarMode === 'hosts'" v-show="ui.sidebarOpen" class="col-start-2 row-start-1" />
      <!-- Not just hidden while the vault is locked: they have names and text of the notes. -->
      <NotesSidebar v-if="vault.ready && ui.sidebarMode === 'notes'" v-show="ui.sidebarOpen" class="col-start-2 row-start-1" />
      <StatusBar :class="compact ? 'col-span-2' : 'col-span-3 row-start-2'" />
    </div>
    <div class="flex min-h-0" :class="[!compact && 'col-start-3 row-start-1', !compact && prefs.value.verticalTabs ? 'flex-row' : 'flex-col']">
      <CompactBar v-if="compact" />
      <TabBar v-else :vertical="prefs.value.verticalTabs" />
      <div class="flex min-h-0 min-w-0 flex-1 flex-col">
        <PaneArea />
        <TransferDock v-if="ui.dockOpen" />
      </div>
    </div>
    <CommandPalette v-if="vault.ready && ui.paletteOpen" :key="ui.paletteScope" />
  </div>
</template>
