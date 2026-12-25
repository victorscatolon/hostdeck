import { defineStore } from "pinia";
import { computed, ref } from "vue";
import { keymapGet, keymapSet } from "@/ipc/commands";
import { isMac, normalizeCombo } from "@/lib/combo";

/**
 * Defaults with Shift for tab actions: Ctrl+letter belongs to the shell (Ctrl+W, Ctrl+D, Ctrl+T, Ctrl+B).
 * `Mod+K` is the exception the product asked for and can be changed.
 */
export const DEFAULT_KEYMAP = {
  palette: "Mod+K",
  toggleSidebar: "Mod+Shift+B",
  focusSearch: "Mod+Shift+L",
  openDeck: "Mod+Shift+H",
  newHost: "Mod+Shift+N",
  localTerminal: "Mod+Shift+T",
  terminals: "Mod+Alt+T",
  closePane: "Mod+Shift+W",
  reopenTab: "Mod+Shift+Z",
  splitRight: "Mod+Shift+D",
  splitDown: "Mod+Shift+E",
  nextTab: isMac ? "Mod+Shift+Right" : "Mod+PageDown",
  previousTab: isMac ? "Mod+Shift+Left" : "Mod+PageUp",
  paneLeft: "Mod+Alt+Left",
  paneRight: "Mod+Alt+Right",
  paneUp: "Mod+Alt+Up",
  paneDown: "Mod+Alt+Down",
  find: "Mod+Shift+F",
  terminalSnippets: "Mod+Shift+S",
  terminalHistory: "Mod+Shift+Y",
  blockPrevious: "Alt+Up",
  blockNext: "Alt+Down",
  copyOutput: "Mod+Shift+G",
  bookmarkBlock: "Mod+Alt+B",
  toggleInput: "Mod+Shift+K",
  syncInput: "Mod+Shift+U",
  toggleTransfers: "Mod+Shift+J",
  newNote: "Mod+Shift+M",
  quickNote: "Mod+Shift+O",
  dailyNote: "Mod+Shift+A",
  noteGraph: "Mod+Alt+G",
  toggleNoteMode: "Mod+Shift+R",
  toggleInspector: "Mod+Shift+I",
  searchNotes: "Mod+Shift+P",
  newRequest: "Mod+Alt+R",
  openApis: "Mod+Alt+H",
  openSettings: "Mod+,",
  lock: "Mod+Shift+X",
} as const;
export type ActionId = keyof typeof DEFAULT_KEYMAP;
export const ACTIONS = Object.keys(DEFAULT_KEYMAP) as ActionId[];
export const defaultCombo = (action: ActionId) => normalizeCombo(DEFAULT_KEYMAP[action]);

export const useKeymap = defineStore("keymap", () => {
  const overrides = ref<Record<string, string>>({});
  const combos = computed(
    () =>
      Object.fromEntries(
        ACTIONS.map((a) => [a, normalizeCombo(overrides.value[a] ?? DEFAULT_KEYMAP[a])]),
      ) as Record<ActionId, string>,
  );
  const actionFor = computed(() => {
    const map = new Map<string, ActionId>();
    const chosen = (a: ActionId) => overrides.value[a] !== undefined;
    // What the user assigned comes last, to win over a default with the same combo.
    for (const a of [...ACTIONS.filter((x) => !chosen(x)), ...ACTIONS.filter(chosen)]) if (combos.value[a]) map.set(combos.value[a], a);
    return map;
  });
  const conflictOf = (action: ActionId) =>
    ACTIONS.find((a) => a !== action && combos.value[a] !== "" && combos.value[a] === combos.value[action]);

  const load = async () => (overrides.value = await keymapGet());
  async function store(next: Record<string, string>) {
    await keymapSet(next);
    overrides.value = next;
  }
  /** Stores only what differs from the default, to follow future changes to the defaults. */
  async function assign(action: ActionId, combo: string) {
    const next = { ...overrides.value };
    if (combo === defaultCombo(action)) delete next[action];
    else next[action] = combo;
    await store(next);
  }
  const reset = () => store({});
  return { overrides, combos, actionFor, conflictOf, load, assign, reset };
});
