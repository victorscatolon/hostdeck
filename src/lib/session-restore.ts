/** Keeps the open tabs, encrypted by the core, to bring them back the next time the app opens. */
import { watch } from "vue";
import { sessionGet, sessionSet } from "@/ipc/commands";
import { usePrefs } from "@/stores/prefs";
import { DECK_TAB, useTabs } from "@/stores/tabs";
import { useVault } from "@/stores/vault";
import { findLeaf } from "./layout";
import { parseLayout, toJson } from "./workspace";

const DELAY = 1500;

export async function saveSession() {
  if (!usePrefs().value.restoreSession || !useVault().ready) return;
  await sessionSet(toJson(useTabs().snapshot()));
}

export async function restoreSession() {
  const tabs = useTabs();
  if (!usePrefs().value.restoreSession || tabs.tabs.length > 1) return;
  const saved = parseLayout(await sessionGet());
  if (!saved?.tabs.length) return;
  await tabs.restore(saved);
  // Opening the app must not connect to a server by itself: a tab only connects when it is shown.
  const shown = findLeaf(tabs.active.root, tabs.active.activeLeaf)?.pane;
  if (shown?.kind !== "terminal" || shown.source.type !== "local") tabs.activate(DECK_TAB);
}

/** Follows the tabs. What changes inside a pane, such as the folder, is saved on closing. */
export function followSession() {
  const tabs = useTabs();
  let timer: ReturnType<typeof setTimeout> | undefined;
  return watch(
    () => [tabs.tabs, tabs.activeId, usePrefs().value.restoreSession],
    () => {
      clearTimeout(timer);
      // Losing the last change is better than bothering whoever is working.
      timer = setTimeout(() => void saveSession().catch(() => undefined), DELAY);
    },
  );
}
