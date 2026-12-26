<script setup lang="ts">
import { Eye, Keyboard, LockOpen, Maximize, Minimize, MonitorOff, Proportions, RotateCw, X } from "@lucide/vue";
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, useTemplateRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import KeyBar from "@/components/KeyBar.vue";
import DesktopScreen from "@/components/desktop/DesktopScreen.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { DesktopEvent } from "@/ipc/bindings/DesktopEvent";
import type { DesktopInput } from "@/ipc/bindings/DesktopInput";
import type { RemoteDesktop } from "@/ipc/bindings/RemoteDesktop";
import { SharedClipboard } from "@/lib/desktop/clipboard";
import { setFullscreen } from "@/lib/desktop/fullscreen";
import { ctrlAltDel } from "@/lib/desktop/keyboard";
import { DesktopSession } from "@/lib/desktop/session";
import { SoundPlayer } from "@/lib/desktop/sound";
import { SCALE_MODES, type ScaleMode } from "@/lib/desktop/view";
import type { Size } from "@/lib/desktop/wire";
import { DESKTOP_PORT } from "@/lib/defaults";
import { toAppError } from "@/lib/errors";
import type { PaneSpec } from "@/lib/layout";
import { onBack } from "@/lib/back";
import { isAndroid } from "@/lib/platform";
import type { TouchKey } from "@/lib/touch-keys";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "desktop" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const entities = useEntities();
const tabs = useTabs();
const ui = useUi();
const vault = useVault();

type Phase = "opening" | "open" | "ended" | "cancelled" | "failed";
const phase = ref<Phase>("opening");
const error = ref<AppError | null>(null);
const insecure = ref(false);
const canResize = ref(false);
const connection = computed(() => entities.desktopById.get(props.pane.connectionId));
/** Editing the connection only counts for the next session. */
const used = shallowRef<RemoteDesktop>();
const name = computed(() => connection.value?.name ?? "");
const host = computed(() => (connection.value?.hostId ? entities.hostById.get(connection.value.hostId) : undefined));

const root = ref<HTMLElement | null>(null);
const tools = ref<HTMLElement | null>(null);
const view = useTemplateRef<InstanceType<typeof DesktopScreen>>("view");
let session: DesktopSession | undefined;
let gone = false;

/** Locking the vault hides the shell and keeps the session: nothing is drawn, heard or sent until it opens again. */
const shown = computed(() => props.visible && vault.ready);
const interactive = computed(() => phase.value === "open" && shown.value && !used.value?.viewOnly);

const sound = new SoundPlayer();
watch(() => vault.ready, (ready) => (sound.muted = !ready));
const clipboard = new SharedClipboard(() => !!used.value?.clipboard && interactive.value && !!view.value?.captured && document.hasFocus());

function onEvent(event: DesktopEvent) {
  if (event.type === "connected") {
    insecure.value = event.insecure;
    canResize.value = event.canResize;
    phase.value = "open";
  } else if (event.type === "clipboard") {
    // Only from the screen in use: another one must not replace what was copied here.
    if (used.value?.clipboard && props.active && shown.value) void clipboard.receive(event.text).catch(() => undefined);
  } else if (event.type === "disconnected") finish(event.error);
}
function finish(reason: AppError | null) {
  const typing = view.value?.captured;
  session?.close();
  session = undefined;
  sound.close();
  error.value = reason;
  phase.value = reason ? (reason.code === "cancelled" ? "cancelled" : "failed") : "ended";
  // The focus was in a field that no longer exists.
  if (typing) void nextTick(() => root.value?.focus());
}
async function connect() {
  session?.close();
  session = undefined;
  if (!connection.value) return;
  view.value?.clear();
  sound.close();
  used.value = { ...connection.value };
  error.value = null;
  insecure.value = canResize.value = false;
  phase.value = "opening";
  const current = new DesktopSession({
    event: onEvent,
    frame: (frame, drawn) => view.value?.draw(frame, drawn),
    cursor: (cursor) => view.value?.setCursor(cursor),
    sound: (piece) => used.value?.audio && sound.play(piece),
    failed: (e) => finish(toAppError(e)),
  });
  session = current;
  try {
    await current.open(props.pane.connectionId, space.value);
  } catch (e) {
    if (gone || session !== current) return;
    finish(toAppError(e));
    if (keyChanged.value) showKeyAlert();
  }
}
function cancel() {
  session?.close();
  session = undefined;
  phase.value = "cancelled";
}

/** The key of the SSH host on the way, or the certificate of the remote computer: both have the same code. */
const sshKeyChanged = computed(() => error.value?.code === "hostKeyChanged" && !!host.value && /^expected (ssh|ecdsa|sk|rsa)-/.test(error.value.detail ?? ""));
const keyChanged = computed(() => error.value?.code === "hostKeyChanged");
function showKeyAlert() {
  const desktop = connection.value;
  if (!desktop || !error.value) return;
  const options = { error: error.value, retry: () => void connect() };
  if (sshKeyChanged.value && host.value) return ui.open("hostKeyChanged", { host: host.value, ...options });
  // The same address as `desktop_target` in the core: each SSH host has its own 127.0.0.1.
  const address = desktop.address.trim() || "127.0.0.1";
  const port = desktop.port || DESKTOP_PORT[desktop.protocol];
  ui.open("hostKeyChanged", { host: { name: desktop.name, address, port }, knownAs: desktop.hostId ? `${desktop.hostId}/${address}` : address, ...options });
}

function onInput(event: DesktopInput, repeat = false) {
  if (event.type !== "releaseAll") {
    if (!interactive.value) return;
    sound.resume();
  }
  session?.input(event, repeat);
}
const syncClipboard = () => session?.deliver((id) => clipboard.send(id));
function sendCtrlAltDel() {
  for (const event of ctrlAltDel()) onInput(event);
  focus();
}

const SCALE = "ui.desktopScale";
const saved = localStorage.getItem(SCALE);
const chosen = ref<ScaleMode>(SCALE_MODES.find((m) => m === saved) ?? "fit");
const mayMatch = computed(() => canResize.value && !used.value?.viewOnly);
const mode = computed(() => (chosen.value === "match" && !mayMatch.value ? "fit" : chosen.value));
const scales = computed((): MenuItem[] =>
  SCALE_MODES.map((m) => ({
    label: t(`desktop.pane.mode.${m}`),
    checked: mode.value === m,
    disabled: m === "match" && !mayMatch.value,
    run: () => {
      chosen.value = m;
      localStorage.setItem(SCALE, m);
    },
  })),
);
/** Until the pane is measured. */
const space = ref<Size>({ width: 1280, height: 800 });
let resizeTimer: ReturnType<typeof setTimeout> | undefined;
watch([space, mode, phase], () => {
  clearTimeout(resizeTimer);
  if (mode.value === "match" && phase.value === "open") resizeTimer = setTimeout(() => session?.resize(space.value), 300);
});

const fullscreen = ref(false);
/** Shows where the buttons went, right after they move. */
const barOpen = ref(false);
let barTimer: ReturnType<typeof setTimeout> | undefined;
function toggleFullscreen(on: boolean) {
  if (fullscreen.value === on) return;
  fullscreen.value = barOpen.value = on;
  clearTimeout(barTimer);
  barTimer = setTimeout(() => (barOpen.value = false), 2500);
  // Without it, the pane still fills the window.
  void setFullscreen(on).catch(() => undefined);
  if (!gone) void nextTick(focus);
}
watch(shown, (now) => !now && toggleFullscreen(false));

function focus() {
  if (interactive.value) view.value?.focus();
  else root.value?.focus();
}
/** Without taking the keys from whoever is typing somewhere else. */
watch(interactive, async (now) => {
  if (!now || !props.active) return;
  await nextTick();
  const at = document.activeElement;
  if (!at || at === document.body || root.value?.contains(at) || !at.closest("input, textarea, [contenteditable], [role=dialog], [role=menu]")) focus();
});

/** Of the bar over the keyboard of a phone. */
const held = ref({ ctrl: false, alt: false });
function press(key: TouchKey) {
  view.value?.press(key, held.value);
  held.value = { ctrl: false, alt: false };
}
const offBack = onBack(() => {
  if (!fullscreen.value) return false;
  toggleFullscreen(false);
  return true;
});

const off = tabs.register(props.leafId, { focus });
onMounted(connect);
onBeforeUnmount(() => {
  gone = true;
  off();
  offBack();
  clearTimeout(resizeTimer);
  toggleFullscreen(false);
  clearTimeout(barTimer);
  session?.close();
  session = undefined;
  sound.close();
});
</script>
<template>
  <div ref="root" tabindex="-1" class="flex flex-col bg-bg outline-none" :class="fullscreen ? 'fixed inset-0 z-40' : 'h-full'" :data-desktop="phase">
    <div v-if="fullscreen && connection?.environment === 'production'" class="prod-strip" role="note" :aria-label="t('env.productionNote')" />
    <div v-if="insecure && phase === 'open'" role="status" class="flex items-center gap-2 border-b border-line bg-panel px-3 py-1 text-xs">
      <LockOpen :size="14" class="shrink-0 text-danger" aria-hidden="true" />
      <span class="min-w-0 flex-1">{{ t("desktop.pane.insecure") }}</span>
      <IconButton :icon="X" :size="13" :label="t('common.dismiss')" @click="((insecure = false), focus())" />
    </div>
    <div class="relative min-h-0 flex-1">
      <!-- Covered, not hidden, while it is not open: the size to ask for is measured before connecting. -->
      <DesktopScreen
        ref="view"
        :name="name"
        :protocol="used?.protocol ?? connection?.protocol ?? 'vnc'"
        :mode="mode"
        :interactive="interactive"
        :shown="shown"
        :frameless="fullscreen"
        :modifiers="held"
        @modified="held = { ctrl: false, alt: false }"
        @input="onInput"
        @clipboard="syncClipboard"
        @leave="tools?.focus()"
        @space="space = $event"
      />
      <div v-if="phase !== 'open' || !connection" class="absolute inset-0 overflow-auto bg-bg">
        <UiEmpty v-if="!connection" fill :icon="MonitorOff" :title="t('desktop.pane.missing')" :body="t('desktop.pane.missingBody')" />
        <div v-else-if="phase === 'opening'" role="status" class="grid min-h-full place-content-center justify-items-center gap-3 p-6">
          <span class="flex items-center gap-2"><UiSpinner />{{ t("desktop.pane.connecting", { name }) }}</span>
          <button type="button" class="btn" @click="cancel">{{ t("common.cancel") }}</button>
        </div>
        <UiError v-else-if="phase === 'failed' && error" :error="error" @retry="connect">
          <button v-if="keyChanged" type="button" class="btn" @click="showKeyAlert">{{ t("hostKey.review") }}</button>
          <button type="button" class="btn" @click="ui.open('desktop', { value: connection })">{{ t("desktop.pane.edit") }}</button>
        </UiError>
        <UiEmpty v-else fill role="status" :icon="MonitorOff" :title="t(phase === 'ended' ? 'desktop.pane.ended' : 'desktop.pane.cancelled')" :body="t(phase === 'ended' ? 'desktop.pane.endedBody' : 'desktop.pane.cancelledBody', { name })">
          <button type="button" class="btn btn-primary" @click="connect">{{ t(phase === "ended" ? "desktop.pane.reconnect" : "desktop.pane.connect") }}</button>
          <button type="button" class="btn" @click="tabs.closeLeaf(leafId)">{{ t("common.close") }}</button>
        </UiEmpty>
      </div>
    </div>

    <KeyBar v-if="isAndroid && interactive" v-model="held" @key="press" @keyboard="view?.type()" />

    <!-- In full screen the buttons wait above the edge, with a handle to bring them down. -->
    <div v-show="fullscreen" class="pointer-events-none absolute inset-x-0 top-0 z-10 flex justify-center">
      <div
        class="pointer-events-auto flex -translate-y-[calc(100%-7px)] flex-col items-center transition-transform focus-within:translate-y-0 hover:translate-y-0 has-[[data-state=open]]:translate-y-0"
        :class="barOpen && 'translate-y-0!'"
        data-test="desktop-bar"
      >
        <div class="flex items-center gap-2 rounded-b-md border border-t-0 border-line bg-panel py-0.5 pl-3 pr-1">
          <span class="max-w-60 truncate font-semibold">{{ name }}</span>
          <div :id="`desktop-bar-${leafId}`" />
        </div>
        <span class="h-[7px] w-16 rounded-b-sm bg-edge" aria-hidden="true" />
      </div>
    </div>
    <Teleport v-if="connection" defer :to="fullscreen ? `#desktop-bar-${leafId}` : `#pane-tools-${leafId}`">
      <div ref="tools" role="toolbar" tabindex="-1" class="flex items-center gap-0.5 rounded-sm" :aria-label="t('desktop.pane.tools')">
        <span v-if="used?.viewOnly" class="mr-1 flex items-center gap-1 text-xs text-muted" :title="t('desktop.pane.viewOnlyHint')"><Eye :size="13" aria-hidden="true" />{{ t("desktop.pane.viewOnly") }}</span>
        <UiMenu :items="scales" align="end"><IconButton :icon="Proportions" :size="14" :label="t('desktop.pane.scale')" /></UiMenu>
        <IconButton v-if="!used?.viewOnly" :icon="Keyboard" :size="14" :label="t('desktop.pane.ctrlAltDel')" :disabled="phase !== 'open'" @click="sendCtrlAltDel" />
        <IconButton :icon="fullscreen ? Minimize : Maximize" :size="14" :label="t(fullscreen ? 'desktop.pane.leaveFullscreen' : 'desktop.pane.fullscreen')" :on="fullscreen" @click="toggleFullscreen(!fullscreen)" />
        <IconButton :icon="RotateCw" :size="14" :label="t('desktop.pane.reconnect')" :disabled="phase === 'opening'" @click="connect" />
      </div>
    </Teleport>
  </div>
</template>
