import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { type AppEvents, fileExternalOverwrite } from "@/ipc/commands";
import { i18n } from "@/i18n";
import { useApi } from "@/stores/api";
import { useContainers } from "@/stores/containers";
import { useConnections } from "@/stores/connections";
import { useEntities } from "@/stores/entities";
import { useForwards } from "@/stores/forwards";
import { useKeymap } from "@/stores/keymap";
import { useMcp } from "@/stores/mcp";
import { useNotes } from "@/stores/notes";
import { usePrefs } from "@/stores/prefs";
import { useSync } from "@/stores/sync";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";
import { noticeClicked } from "./notifications";
import { baseName } from "./paths";

const on = <K extends keyof AppEvents>(name: K, handler: (payload: AppEvents[K]) => void) =>
  listen<AppEvents[K]>(name, (e) => handler(e.payload));

/** Wires the core's low-volume events to the stores. */
export async function bindCoreEvents(): Promise<UnlistenFn> {
  const { t } = i18n.global;
  const ui = useUi();
  const connections = useConnections();
  const unlisten = await Promise.all([
    on("vault:changed", (s) => (useVault().status = s)),
    on("entities:changed", ({ kinds }) => {
      if (!useVault().ready) return;
      useEntities().reloadKinds(kinds).catch(ui.fail);
      if (kinds.includes("setting")) {
        usePrefs().load().catch(ui.fail);
        useKeymap().load().catch(ui.fail);
      }
    }),
    on("notes:changed", (e) => {
      if (useVault().ready) useNotes().changed(e).catch(ui.fail);
    }),
    on("api:changed", (e) => {
      if (useVault().ready) useApi().changed(e).catch(ui.fail);
    }),
    on("api:device-code", (e) => {
      if (useVault().ready) useApi().deviceCode = e;
    }),
    on("ssh:connection", connections.update),
    on("ssh:host-key", (p) => connections.ask({ type: "hostKey", ...p })),
    on("ssh:auth-prompt", (p) => connections.ask({ type: "auth", ...p })),
    on("forwards:changed", useForwards().set),
    on("containers:engines", useContainers().set),
    on("notification:opened", noticeClicked),
    on("mcp:changed", () => {
      if (useVault().ready) useMcp().refresh().catch(ui.fail);
    }),
    on("mcp:activity", (e) => {
      if (useVault().ready) useMcp().record(e);
    }),
    on("sync:status", useSync().set),
    on("files:external-edit", ({ file, status, message }) => {
      const name = baseName(file.path);
      if (status === "uploaded") ui.ok(t("editor.externalUploaded", { name }));
      else
        ui.toast(
          "error",
          t(status === "remoteChanged" ? "editor.externalRemoteChanged" : "editor.externalFailed", { name }),
          message ?? t("editor.externalAction"),
          undefined,
          status === "remoteChanged" ? { label: t("editor.externalOverwrite"), run: () => fileExternalOverwrite(file) } : undefined,
        );
    }),
  ]);
  return () => unlisten.forEach((off) => off());
}
