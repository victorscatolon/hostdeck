<script setup lang="ts">
import { ConfigProvider } from "reka-ui";
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { bindCoreEvents } from "./lib/events";
import { guardClose } from "./lib/window";
import { useConnections } from "./stores/connections";
import { useEntities } from "./stores/entities";
import { useForwards } from "./stores/forwards";
import { useKeymap } from "./stores/keymap";
import { usePrefs } from "./stores/prefs";
import { useSync } from "./stores/sync";
import { useTabs } from "./stores/tabs";
import { useTransfers } from "./stores/transfers";
import { useUi } from "./stores/ui";
import { useUpdates } from "./stores/updates";
import { useVault } from "./stores/vault";
import Toasts from "./components/Toasts.vue";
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

async function start() {
  const results = await Promise.allSettled([
    entities.loadAll(),
    prefs.load(),
    useKeymap().load(),
    useConnections().load(),
    useForwards().load(),
    useSync().load(),
    useTransfers().subscribe(),
  ]);
  started.value = true;
  for (const r of results) if (r.status === "rejected") ui.fail(r.reason);
  // After the preferences, which may turn the check off.
  void useUpdates().start().catch(ui.fail);
}
watch(() => vault.ready, (ready) => ready && void start(), { immediate: true });
watch(() => vault.ready, (ready) => {
  if (!ready) ui.paletteOpen = false;
});

const block = (e: Event) => {
  // The WebView's native menu (reload, inspect) is not part of the app.
  if (!(e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement)) e.preventDefault();
};
const noDrop = (e: DragEvent) => e.preventDefault();

onMounted(async () => {
  addEventListener("pointerdown", vault.touch, { capture: true, passive: true });
  addEventListener("keydown", vault.touch, { capture: true, passive: true });
  addEventListener("contextmenu", block);
  addEventListener("dragover", noDrop);
  addEventListener("drop", noDrop);
  off = await bindCoreEvents();
  await guardClose(async () => !vault.ready || (await useTabs().mayCloseAll()));
  await vault.refresh();
});
onBeforeUnmount(() => {
  off?.();
  removeEventListener("pointerdown", vault.touch, { capture: true });
  removeEventListener("keydown", vault.touch, { capture: true });
  removeEventListener("contextmenu", block);
  removeEventListener("dragover", noDrop);
  removeEventListener("drop", noDrop);
});
</script>
<template>
  <ConfigProvider :scroll-body="false">
    <VaultScreen v-if="!vault.ready" />
    <Shell v-if="started" v-show="vault.ready" :inert="!vault.ready" />
    <DialogHost v-if="vault.ready && started" />
    <Toasts />
  </ConfigProvider>
</template>
