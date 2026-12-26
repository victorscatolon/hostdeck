<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted } from "vue";
import { openLocalTerminal, toggleSyncInput } from "@/lib/actions";
import { newRequest } from "@/lib/api/collections/actions";
import { comboFromEvent } from "@/lib/combo";
import { newHost } from "@/lib/defaults";
import { newNote, openDaily, openGraph, searchNotes } from "@/lib/notes/actions";
import { useConnections } from "@/stores/connections";
import { useMcp } from "@/stores/mcp";
import { useKeymap, type ActionId } from "@/stores/keymap";
import { usePrefs } from "@/stores/prefs";
import { useTabs, type BlockAction } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";
import CommandPalette from "./CommandPalette.vue";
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
  localTerminal: () => openLocalTerminal(),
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
onMounted(() => addEventListener("keydown", onKey, { capture: true }));
onBeforeUnmount(() => removeEventListener("keydown", onKey, { capture: true }));
</script>
<template>
  <div class="grid h-full grid-cols-[44px_auto_minmax(0,1fr)] grid-rows-[minmax(0,1fr)_auto]">
    <NavRail />
    <Sidebar v-if="ui.sidebarMode === 'hosts'" v-show="ui.sidebarOpen" class="col-start-2 row-start-1" />
    <!-- Not just hidden while the vault is locked: they have names and text of the notes. -->
    <NotesSidebar v-if="vault.ready && ui.sidebarMode === 'notes'" v-show="ui.sidebarOpen" class="col-start-2 row-start-1" />
    <div class="col-start-3 flex min-h-0" :class="prefs.value.verticalTabs ? 'flex-row' : 'flex-col'">
      <TabBar :vertical="prefs.value.verticalTabs" />
      <div class="flex min-h-0 min-w-0 flex-1 flex-col">
        <PaneArea />
        <TransferDock v-if="ui.dockOpen" />
      </div>
    </div>
    <StatusBar class="col-span-3" />
    <CommandPalette v-if="vault.ready && ui.paletteOpen" :key="ui.paletteScope" />
  </div>
</template>
