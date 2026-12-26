import { openUrl } from "@tauri-apps/plugin-opener";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { defineStore } from "pinia";
import { computed, ref, shallowRef } from "vue";
import { t } from "@/i18n";
import { deviceLatestVersion, updatePrepare, updateRestart, updatesEnabled } from "@/ipc/commands";
import { mayLeaveNotes } from "@/lib/notes/actions";
import { isAndroid } from "@/lib/platform";
import { useSubmit } from "@/lib/use-form";
import { useConnections } from "./connections";
import { usePrefs } from "./prefs";
import { useTabs } from "./tabs";
import { useTransfers } from "./transfers";
import { useUi } from "./ui";

const EVERY = 24 * 60 * 60_000;
/** Shorter than the interval: a computer that sleeps does not count the time in timers. */
const TICK = 30 * 60_000;

export const useUpdates = defineStore("updates", () => {
  const { busy, error, submit } = useSubmit();
  const enabled = ref(false);
  /** `restart`: the app only works again after restarting, updated or not. */
  const state = ref<"idle" | "latest" | "available" | "ready" | "restart">("idle");
  const update = shallowRef<Update | null>(null);
  const progress = ref<{ done: number; total: number } | null>(null);
  /** On a phone the app does not replace itself: the page of the version has the file to install. */
  const published = shallowRef<{ version: string; url: string } | null>(null);
  const version = computed(() => update.value?.version ?? published.value?.version ?? "");
  const pending = computed(() => update.value !== null || published.value !== null);
  let last = 0;
  let timer: ReturnType<typeof setInterval> | undefined;

  async function find() {
    // A downloaded update is not thrown away by another check.
    if (state.value === "ready" || state.value === "restart") return;
    if (isAndroid) {
      published.value = await deviceLatestVersion();
      last = Date.now();
      state.value = published.value ? "available" : "latest";
      return;
    }
    const found = await check();
    last = Date.now();
    await update.value?.close().catch(() => undefined);
    update.value = found;
    state.value = found ? "available" : "latest";
  }
  const look = () => submit(find);

  /** Without a network there is nothing to tell the person: it tries again later. */
  async function automatic() {
    if (!enabled.value || busy.value || !usePrefs().value.checkUpdates || Date.now() - last < EVERY) return;
    await submit(() => find().catch(() => undefined));
  }
  async function start() {
    enabled.value = isAndroid || (await updatesEnabled());
    if (!enabled.value || timer) return;
    timer = setInterval(() => void automatic(), TICK);
    await automatic();
  }

  const download = () =>
    submit(async () => {
      progress.value = { done: 0, total: 0 };
      try {
        await update.value?.download((e) => {
          if (e.event === "Started") progress.value = { done: 0, total: e.data.contentLength ?? 0 };
          else if (e.event === "Progress" && progress.value) progress.value = { ...progress.value, done: progress.value.done + e.data.chunkLength };
        });
        state.value = "ready";
      } finally {
        progress.value = null;
      }
    });

  /** The same guards as closing the window, plus what an update would interrupt. */
  async function mayRestart() {
    if (!(await useTabs().mayCloseAll()) || !(await mayLeaveNotes())) return false;
    const online = [...useConnections().byHost.values()].some((c) => c.state.state === "connected");
    if (!online && !useTransfers().live.length) return true;
    return useUi().confirm({ title: t("update.interruptTitle"), body: t("update.interruptBody"), confirmLabel: t("update.install") });
  }
  const install = () =>
    submit(async () => {
      if (!(await mayRestart())) return;
      // On Windows the installer ends the process, so the core has to close first.
      if (await updatePrepare()) state.value = "restart";
      await update.value?.install();
      state.value = "restart";
      await updateRestart();
    });
  function show() {
    if (published.value) void openUrl(published.value.url).catch(useUi().fail);
    else useUi().open("update", {});
  }
  const restart = () => submit(updateRestart);

  return { enabled, state, update, version, pending, progress, busy, error, start, automatic, look, show, download, install, restart };
});
