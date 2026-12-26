<script setup lang="ts">
import { ConfigProvider } from "reka-ui";
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { t } from "./i18n";
import { globalShortcutSet } from "./ipc/commands";
import { followBack } from "./lib/back";
import { displayCombo } from "./lib/combo";
import { toAppError } from "./lib/errors";
import { bindCoreEvents } from "./lib/events";
import { openWaiting } from "./lib/notifications";
import { mayLeaveApp } from "./lib/notes/actions";
import { flushNoteDocs, lockNoteDocs, unlockNoteDocs } from "./lib/notes/doc";
import { forgetNotes } from "./lib/notes/lock";
import { followSession, restoreSession, saveSession } from "./lib/session-restore";
import { isAndroid } from "./lib/platform";
import { guardClose } from "./lib/window";
import { useApi } from "./stores/api";
import { useContainers } from "./stores/containers";
import { useConnections } from "./stores/connections";
import { useEntities } from "./stores/entities";
import { useForwards } from "./stores/forwards";
import { useKeymap } from "./stores/keymap";
import { useMcp } from "./stores/mcp";
import { useNotes } from "./stores/notes";
import { usePrefs } from "./stores/prefs";
import { useSync } from "./stores/sync";
import { useTerminals } from "./stores/terminals";
import { useTransfers } from "./stores/transfers";
import { useUi } from "./stores/ui";
import { useUpdates } from "./stores/updates";
import { useVault } from "./stores/vault";
import Toasts from "./components/Toasts.vue";
import TooltipHost from "./components/TooltipHost.vue";
import VaultScreen from "./views/VaultScreen.vue";
import Shell from "./components/Shell.vue";
import DialogHost from "./components/DialogHost.vue";

const vault = useVault();
const ui = useUi();
const prefs = usePrefs();
const entities = useEntities();
/** After the first unlock the shell stays mounted: locking does not take down open sessions. */
const started = ref(false);
let off: (() => void) | undefined;
let offBack: (() => void) | undefined;

async function start() {
  const results = await Promise.allSettled([
    entities.loadAll(),
    prefs.load(),
    useNotes().load(),
    useApi().load(),
    useKeymap().load(),
    useConnections().load(),
    useForwards().load(),
    useSync().load(),
    useMcp().load(),
    useTransfers().subscribe(),
  ]);
  const first = !started.value;
  started.value = true;
  for (const r of results) if (r.status === "rejected") ui.fail(r.reason);
  if (first) {
    await restoreSession().catch(ui.fail);
    followSession();
  }
  openWaiting();
  void useContainers().start();
  if (!isAndroid) void useTerminals().loadShells().catch(() => undefined);
  // After the preferences, which may turn the check off.
  void useUpdates().start().catch(ui.fail);
}
watch(() => vault.ready, (ready) => ready && void start(), { immediate: true });
// Synchronous, so that the texts are forgotten before the panes that show them unmount.
watch(() => vault.ready, (ready) => {
  if (ready) return unlockNoteDocs();
  lockNoteDocs();
  forgetNotes();
  ui.paletteOpen = false;
}, { flush: "sync" });

watch(
  () => (started.value ? prefs.value.globalShortcut : null),
  (combo, before) => {
    // Nothing to undo when the app opens without one.
    if (isAndroid || combo === null || (!combo && !before)) return;
    globalShortcutSet(combo).catch((e: unknown) => ui.toast("error", t("settings.globalFailed", { combo: displayCombo(combo) }), t("settings.globalFailedBody"), toAppError(e)));
  },
);

const block = (e: Event) => {
  // The WebView's native menu (reload, inspect) is not part of the app.
  if (!(e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement)) e.preventDefault();
};
/** Docker may have been installed or started in the meantime. */
const lookForEngines = () => vault.ready && void useContainers().refresh().catch(() => undefined);
/** The system may end an app that left the screen, without telling. */
const onHide = () => {
  if (!isAndroid || !document.hidden) return;
  void flushNoteDocs().catch(() => undefined);
  void saveSession().catch(() => undefined);
};
const noDrop = (e: DragEvent) => e.preventDefault();

onMounted(async () => {
  addEventListener("pointerdown", vault.touch, { capture: true, passive: true });
  addEventListener("keydown", vault.touch, { capture: true, passive: true });
  addEventListener("contextmenu", block);
  addEventListener("dragover", noDrop);
  addEventListener("drop", noDrop);
  addEventListener("focus", lookForEngines);
  document.addEventListener("visibilitychange", onHide);
  offBack = await followBack();
  off = await bindCoreEvents();
  await guardClose(async () => {
    if (!(await mayLeaveApp())) return false;
    // A failure here must not keep the window open.
    await saveSession().catch(() => undefined);
    return true;
  });
  await vault.refresh();
});
onBeforeUnmount(() => {
  off?.();
  offBack?.();
  document.removeEventListener("visibilitychange", onHide);
  removeEventListener("pointerdown", vault.touch, { capture: true });
  removeEventListener("keydown", vault.touch, { capture: true });
  removeEventListener("contextmenu", block);
  removeEventListener("dragover", noDrop);
  removeEventListener("drop", noDrop);
  removeEventListener("focus", lookForEngines);
});
</script>
<template>
  <ConfigProvider :scroll-body="false">
    <VaultScreen v-if="!vault.ready" />
    <Shell v-if="started" v-show="vault.ready" :inert="!vault.ready" />
    <DialogHost v-if="vault.ready && started" />
    <Toasts />
    <TooltipHost />
  </ConfigProvider>
</template>
