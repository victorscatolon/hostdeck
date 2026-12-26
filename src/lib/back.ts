/** The back button of a phone: undoes the last thing that opened, and at the end leaves the app. */
import { deviceHide } from "@/ipc/commands";
import { DECK_TAB, useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";
import { isAndroid } from "./platform";

/** Something of a pane that covers it, such as the full screen. Returns whether there was anything to close. */
const layers = new Set<() => boolean>();
export function onBack(close: () => boolean) {
  layers.add(close);
  return () => void layers.delete(close);
}

/** Menus, lists and dialogs all close with Esc, and know when they must not. */
const OPEN = '[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"][data-state="open"], [data-reka-popper-content-wrapper]';

export function goBack() {
  const ui = useUi();
  const tabs = useTabs();
  if (document.querySelector(OPEN)) {
    const at = document.activeElement ?? document.body;
    at.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", code: "Escape", bubbles: true, cancelable: true }));
    return;
  }
  if (!useVault().ready) return deviceHide();
  if (ui.drawer) return void (ui.drawer = false);
  for (const close of [...layers].reverse()) if (close()) return;
  if (ui.dockOpen) return void (ui.dockOpen = false);
  if (tabs.activeId !== DECK_TAB) return tabs.activate(DECK_TAB);
  return deviceHide();
}
/** The activity asks the page first (`MainActivity.kt`), and hides the app when nobody answers. */
export function followBack(): () => void {
  if (!isAndroid) return () => undefined;
  const answer = (e: Event) => {
    e.preventDefault();
    void goBack();
  };
  window.addEventListener("device-back", answer);
  return () => window.removeEventListener("device-back", answer);
}
