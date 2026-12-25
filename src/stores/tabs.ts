import { defineStore } from "pinia";
import { computed, ref, shallowRef } from "vue";
import {
  findLeaf,
  leaf,
  leaves,
  mapLeaf,
  neighbor,
  newId,
  removeLeaf,
  resizeSplit,
  splitLeaf,
  withNewIds,
  type Direction,
  type LayoutNode,
  type Leaf,
  type PaneSpec,
  type SingletonKind,
  type SplitDir,
} from "@/lib/layout";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { SnippetCall } from "@/ipc/bindings/SnippetCall";
import type { SavedLayout } from "@/lib/workspace";

export interface Tab {
  id: string;
  root: LayoutNode;
  activeLeaf: string;
}
/** What the core writes in a terminal by itself, because it has secrets. */
export type TerminalDelivery = { type: "secret"; secretId: string } | { type: "snippet"; call: SnippetCall; submit: boolean };
/** What a live pane offers the shell: state to save and a closing guard. */
export type TerminalPanelTab = "snippets" | "keys" | "history" | "blocks" | "themes";
export interface PaneHooks {
  snapshot?: () => PaneSpec;
  /** Receives the panes that close together with this one, itself included. */
  canClose?: (closing: readonly string[]) => boolean | Promise<boolean>;
  find?: () => void;
  /** Receives the focus when the pane becomes the active one. */
  focus?: () => void;
  /** Writes to the shell (snippet) or at the cursor of a note. */
  insert?: (text: string) => void;
  /** Markdown notes only: inserts a filled template, joining its properties with those of the note. */
  template?: (text: string) => void;
  /** Terminals only: the same, for what has secrets. */
  deliver?: (item: TerminalDelivery) => void;
  /** Terminals only: opens the side panel on a tab, or closes it when it is already there. */
  panel?: (tab: TerminalPanelTab) => void;
  /** Terminals only: what was typed in another terminal of the tab. */
  type?: (data: string) => void;
  /** Terminals only: `false` when there are no blocks to act on, and the keys belong to the program. */
  block?: (action: BlockAction) => boolean;
  /** Text editor only. */
  goTo?: (line: number) => void;
  /** Notes only: scrolls to a line (from 1) or to a `#heading` or `#^block`, and puts the cursor there. */
  reveal?: (target: NoteAnchor) => void;
  /** Notes only: between editing and reading. */
  toggleMode?: () => void;
  /** Notes only: shows or hides the details at the side. */
  inspect?: () => void;
  /** Collections only: shows a request, or opens an unsaved one. */
  openRequest?: (requestId: string | null, draft?: ApiRequest) => void;
}
export type NoteAnchor = { line: number } | { subpath: string };
export type BlockAction = "previous" | "next" | "copyOutput" | "bookmark";
/** Closed tabs that can come back. */
const MAX_CLOSED = 20;

const tabOf = (pane: PaneSpec, id: string = newId()): Tab => {
  const l = leaf(pane);
  return { id, root: l, activeLeaf: l.id };
};
export const DECK_TAB = "deck";

export const useTabs = defineStore("tabs", () => {
  // The first tab is always the deck and does not close.
  const tabs = shallowRef<Tab[]>([tabOf({ kind: "deck" }, DECK_TAB)]);
  const activeId = ref(DECK_TAB);
  const active = computed(() => tabs.value.find((x) => x.id === activeId.value) ?? tabs.value[0]);
  const activeLeaf = computed<Leaf | undefined>(() => findLeaf(active.value.root, active.value.activeLeaf));
  const hooks = new Map<string, PaneHooks>();
  const closed = shallowRef<{ root: LayoutNode; at: number }[]>([]);
  /** A pane and the view inside it can both register; the last one wins on the same hook. */
  const parts = new Map<string, PaneHooks[]>();

  const register = (leafId: string, h: PaneHooks) => {
    const apply = (list: PaneHooks[]) => {
      parts.set(leafId, list);
      if (list.length) return void hooks.set(leafId, Object.assign({}, ...list) as PaneHooks);
      parts.delete(leafId);
      hooks.delete(leafId);
    };
    apply([...(parts.get(leafId) ?? []), h]);
    return () => apply((parts.get(leafId) ?? []).filter((x) => x !== h));
  };
  const replace = (tab: Tab) => (tabs.value = tabs.value.map((x) => (x.id === tab.id ? tab : x)));
  const tabOfLeaf = (leafId: string) => tabs.value.find((x) => findLeaf(x.root, leafId));

  function activate(id: string) {
    activeId.value = id;
    requestAnimationFrame(() => hooks.get(active.value.activeLeaf)?.focus?.());
  }
  function focusLeaf(leafId: string, takeFocus = false) {
    const tab = tabOfLeaf(leafId);
    if (!tab) return;
    if (tab.activeLeaf !== leafId) replace({ ...tab, activeLeaf: leafId });
    if (activeId.value !== tab.id) activeId.value = tab.id;
    if (takeFocus) requestAnimationFrame(() => hooks.get(leafId)?.focus?.());
  }

  /** Opens in a new tab or beside the active pane. */
  function open(pane: PaneSpec, split?: SplitDir): string {
    const tab = active.value;
    if (split && tab.id !== DECK_TAB) {
      const added = leaf(pane);
      replace({ ...tab, root: splitLeaf(tab.root, tab.activeLeaf, split, added), activeLeaf: added.id });
      return added.id;
    }
    const created = tabOf(pane);
    const at = tabs.value.findIndex((x) => x.id === activeId.value);
    tabs.value = [...tabs.value.slice(0, at + 1), created, ...tabs.value.slice(at + 1)];
    activeId.value = created.id;
    return created.activeLeaf;
  }
  function openSingleton(kind: SingletonKind) {
    if (kind === "deck") return activate(DECK_TAB);
    for (const tab of tabs.value) {
      const found = leaves(tab.root).find((l) => l.pane.kind === kind);
      if (found) return focusLeaf(found.id, true);
    }
    open({ kind });
  }
  function duplicate(leafId: string, dir: SplitDir) {
    const tab = tabOfLeaf(leafId);
    const source = tab && findLeaf(tab.root, leafId);
    if (!tab || !source || tab.id === DECK_TAB) return;
    const pane = hooks.get(leafId)?.snapshot?.() ?? source.pane;
    const copy: PaneSpec = pane.kind === "database" ? { ...pane, queries: [] } : structuredClone(pane);
    const added = leaf(copy);
    replace({ ...tab, root: splitLeaf(tab.root, leafId, dir, added), activeLeaf: added.id });
  }

  const mayClose = async (ids: string[]) => {
    for (const id of ids) {
      const guard = hooks.get(id)?.canClose;
      if (!guard) continue;
      focusLeaf(id);
      if (!(await guard(ids))) return false;
    }
    return true;
  };
  const mayCloseAll = () => mayClose(tabs.value.flatMap((x) => leaves(x.root).map((l) => l.id)));
  function remember(tab: Tab) {
    const at = tabs.value.findIndex((x) => x.id === tab.id);
    closed.value = [...closed.value.slice(1 - MAX_CLOSED), { root: fill(tab.root), at }];
  }
  /** Brings back the last closed tab, with new sessions in the same places. */
  function reopen() {
    const last = closed.value.at(-1);
    if (!last) return;
    closed.value = closed.value.slice(0, -1);
    const root = withNewIds(last.root);
    const tab = { id: newId(), root, activeLeaf: leaves(root)[0].id };
    const at = Math.min(Math.max(1, last.at), tabs.value.length);
    tabs.value = [...tabs.value.slice(0, at), tab, ...tabs.value.slice(at)];
    activate(tab.id);
  }
  function dropTab(id: string) {
    const at = tabs.value.findIndex((x) => x.id === id);
    if (at <= 0) return;
    tabs.value = tabs.value.filter((x) => x.id !== id);
    if (activeId.value === id) activate(tabs.value[Math.min(at, tabs.value.length - 1)].id);
  }
  async function closeTab(id: string) {
    const tab = tabs.value.find((x) => x.id === id);
    if (!tab || id === DECK_TAB) return false;
    if (!(await mayClose(leaves(tab.root).map((l) => l.id)))) return false;
    remember(tab);
    dropTab(id);
    return true;
  }
  async function closeLeaf(leafId: string) {
    if (!(await mayClose([leafId]))) return;
    const tab = tabOfLeaf(leafId);
    if (!tab || tab.id === DECK_TAB) return;
    const root = removeLeaf(tab.root, leafId);
    if (!root) {
      remember(tab);
      return dropTab(tab.id);
    }
    const activeLeafId = tab.activeLeaf === leafId ? leaves(root)[0].id : tab.activeLeaf;
    replace({ ...tab, root, activeLeaf: activeLeafId });
    requestAnimationFrame(() => hooks.get(activeLeafId)?.focus?.());
  }
  async function closeOthers(id: string) {
    for (const tab of tabs.value.filter((x) => x.id !== id && x.id !== DECK_TAB)) {
      if (!(await closeTab(tab.id))) return;
    }
  }
  /** Closes whatever depended on a deleted entity. */
  function closeWhere(match: (pane: PaneSpec) => boolean) {
    const kept = closed.value.filter((x) => !leaves(x.root).some((l) => match(l.pane)));
    for (const tab of [...tabs.value]) {
      for (const l of leaves(tab.root).filter((x) => match(x.pane))) {
        hooks.delete(l.id);
        void closeLeaf(l.id).then(() => (closed.value = kept));
      }
    }
    closed.value = kept;
  }

  function setPane(leafId: string, pane: PaneSpec) {
    const tab = tabOfLeaf(leafId);
    if (tab) replace({ ...tab, root: mapLeaf(tab.root, leafId, (l) => ({ ...l, pane })) });
  }
  function resize(tabId: string, splitId: string, index: number, delta: number) {
    const tab = tabs.value.find((x) => x.id === tabId);
    if (tab) replace({ ...tab, root: resizeSplit(tab.root, splitId, index, delta) });
  }
  function focusNeighbor(direction: Direction) {
    const next = neighbor(active.value.root, active.value.activeLeaf, direction);
    if (next) focusLeaf(next, true);
  }
  function cycle(step: number) {
    const at = tabs.value.findIndex((x) => x.id === activeId.value);
    activate(tabs.value[(at + step + tabs.value.length) % tabs.value.length].id);
  }
  function selectIndex(index: number) {
    const tab = tabs.value[index];
    if (tab) activate(tab.id);
  }
  function move(id: string, to: number) {
    const from = tabs.value.findIndex((x) => x.id === id);
    const target = Math.max(1, Math.min(to, tabs.value.length - 1));
    if (from <= 0 || from === target) return;
    const next = [...tabs.value];
    next.splice(target, 0, ...next.splice(from, 1));
    tabs.value = next;
  }

  /** The tree with the live state of its panes. */
  const fill = (node: LayoutNode): LayoutNode =>
    node.type === "leaf"
      ? { ...node, pane: hooks.get(node.id)?.snapshot?.() ?? node.pane }
      : { ...node, children: node.children.map(fill) };
  function snapshot(): SavedLayout {
    const rest = tabs.value.filter((x) => x.id !== DECK_TAB);
    return {
      version: 1,
      active: rest.findIndex((x) => x.id === activeId.value),
      tabs: rest.map((x) => ({ root: fill(x.root) })),
    };
  }
  /** Replaces all tabs with those of the workspace; aborts if a pane refuses to close. */
  async function restore(saved: SavedLayout) {
    if (!(await mayCloseAll())) return false;
    const restored = saved.tabs.map(({ root }) => ({ id: newId(), root, activeLeaf: leaves(root)[0].id }));
    tabs.value = [tabs.value[0], ...restored];
    activeId.value = restored[saved.active]?.id ?? DECK_TAB;
    return true;
  }

  return {
    tabs,
    activeId,
    active,
    activeLeaf,
    hooks,
    register,
    activate,
    focusLeaf,
    open,
    openSingleton,
    duplicate,
    mayCloseAll,
    closeTab,
    closeLeaf,
    closed,
    reopen,
    closeOthers,
    closeWhere,
    setPane,
    resize,
    focusNeighbor,
    cycle,
    selectIndex,
    move,
    snapshot,
    restore,
  };
});
