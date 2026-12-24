/** Actions shared by the deck, sidebar, palette and menus. */
import {
  ArrowDownToLine,
  ArrowUpFromLine,
  Columns2,
  Copy,
  Database,
  Folder,
  NotebookText,
  Pencil,
  Plus,
  SquareTerminal,
  Star,
  Trash2,
  Unplug,
} from "@lucide/vue";
import { t } from "@/i18n";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import type { FileRef } from "@/ipc/bindings/FileRef";
import type { Group } from "@/ipc/bindings/Group";
import type { Host } from "@/ipc/bindings/Host";
import type { Snippet } from "@/ipc/bindings/Snippet";
import type { SnippetCall } from "@/ipc/bindings/SnippetCall";
import { sshDisconnect } from "@/ipc/commands";
import type { MenuItem } from "@/components/ui/types";
import { useConnections } from "@/stores/connections";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { newDb, newHost } from "./defaults";
import { ENGINES } from "./engines";
import { isSsh } from "./host";
import type { PaneSpec, SplitDir } from "./layout";
import { fillSnippet, snippetCredentials, snippetVars } from "./snippet";

const LOCAL_HOME: FileRef = { side: { type: "local" }, path: "" };
export const remoteRef = (hostId: string, path = ""): FileRef => ({ side: { type: "remote", hostId }, path });

export const openTerminal = (hostId: string, cwd: string | null = null, split?: SplitDir) =>
  useTabs().open({ kind: "terminal", source: { type: "ssh", hostId, cwd } }, split);
export const openLocalTerminal = (cwd: string | null = null, split?: SplitDir) =>
  useTabs().open({ kind: "terminal", source: { type: "local", cwd } }, split);
export const openFiles = (hostId: string | null, split?: SplitDir) =>
  useTabs().open({ kind: "files", left: LOCAL_HOME, right: hostId ? remoteRef(hostId) : LOCAL_HOME }, split);
export const openEditor = (file: FileRef) => useTabs().open({ kind: "editor", file });
export const openDatabase = (connectionId: string, split?: SplitDir) =>
  useTabs().open({ kind: "database", connectionId, queries: [] }, split);

export const newDbForHost = (host: Host) =>
  useUi().open("database", {
    value: { ...newDb(), hostId: host.id, environment: host.environment, name: `${host.name} db` },
  });

export async function toggleFavorite(kind: "host" | "dbConnection", item: Host | DbConnection) {
  const value = { ...item, favorite: !item.favorite };
  await (kind === "host"
    ? useEntities().save("host", value as Host)
    : useEntities().save("dbConnection", value as DbConnection));
}

/**
 * Asks for the variables, one by one; `null` when one of them is cancelled. With credentials, the core is the one that fills
 * the text.
 */
export async function snippetInput(s: Snippet): Promise<{ text: string } | { call: SnippetCall } | null> {
  const credentials = snippetCredentials(s, useEntities().credentialById);
  const values: Record<string, string> = {};
  for (const v of snippetVars(s.body)) {
    if (Object.hasOwn(credentials, v.name)) continue;
    const value = await useUi().prompt({ title: s.name, label: v.name, value: v.initial, confirmLabel: t("common.continue") });
    if (value === null) return null;
    values[v.name] = value;
  }
  const body = s.body.replace(/\n+$/, "");
  if (Object.keys(credentials).length) return { call: { body, values, credentials } };
  return { text: fillSnippet(body, values).replace(/\n+$/, "") };
}

const usesHost = (pane: PaneSpec, id: string) => {
  const refs = pane.kind === "files" ? [pane.left, pane.right] : pane.kind === "editor" ? [pane.file] : [];
  return (
    (pane.kind === "terminal" && pane.source.type === "ssh" && pane.source.hostId === id) ||
    refs.some((r) => r.side.type === "remote" && r.side.hostId === id)
  );
};

export async function deleteHost(host: Host) {
  const entities = useEntities();
  // The core does not delete in cascade: warn about what will stop working.
  const affected = [
    ...entities.lists.dbConnection.filter((d) => d.hostId === host.id).map((d) => d.name),
    ...entities.lists.forward.filter((f) => f.hostId === host.id).map((f) => f.name),
    ...entities.lists.host.filter((h) => h.jumpHostIds.includes(host.id)).map((h) => h.name),
  ];
  const ok = await useUi().confirm({
    title: t("host.deleteTitle", { name: host.name }),
    body: affected.length ? t("host.deleteAffected") : t("common.cannotUndo"),
    items: affected,
    confirmLabel: t("common.delete"),
    danger: true,
  });
  if (!ok) return;
  await entities.remove("host", host.id);
  useTabs().closeWhere((p) => usesHost(p, host.id));
}

export async function deleteDatabase(db: DbConnection) {
  const ok = await useUi().confirm({
    title: t("db.deleteTitle", { name: db.name }),
    body: t("db.deleteBody"),
    confirmLabel: t("common.delete"),
    danger: true,
  });
  if (!ok) return;
  await useEntities().remove("dbConnection", db.id);
  useTabs().closeWhere((p) => p.kind === "database" && p.connectionId === db.id);
}

export async function deleteGroup(group: Group) {
  const ok = await useUi().confirm({
    title: t("group.deleteTitle", { name: group.name }),
    body: t(group.scope === "database" ? "group.deleteBodyDb" : "group.deleteBody"),
    confirmLabel: t("common.delete"),
    danger: true,
  });
  if (!ok) return;
  const entities = useEntities();
  // The content moves up one level instead of vanishing with the group.
  for (const g of entities.lists.group.filter((x) => x.parentId === group.id)) {
    await entities.save("group", { ...g, parentId: group.parentId });
  }
  for (const h of entities.lists.host.filter((x) => x.groupId === group.id)) {
    await entities.save("host", { ...h, groupId: group.parentId });
  }
  for (const d of entities.lists.dbConnection.filter((x) => x.groupId === group.id)) {
    await entities.save("dbConnection", { ...d, groupId: group.parentId });
  }
  await entities.remove("group", group.id);
}

/** What the main click on a host opens. */
export const openHost = (host: Host) => (isSsh(host) ? openTerminal(host.id) : openFiles(host.id));

const canSplit = () => useTabs().activeId !== "deck";

export function hostMenu(host: Host): MenuItem[] {
  const ui = useUi();
  const dbs = useEntities().dbsByHost.get(host.id) ?? [];
  const connected = useConnections().stateOf(host.id) !== "disconnected";
  const ssh = isSsh(host);
  return [
    ...(ssh
      ? [
          { label: t("host.terminal"), icon: SquareTerminal, run: () => openTerminal(host.id) },
          { label: t("host.terminalBeside"), icon: Columns2, disabled: !canSplit(), run: () => openTerminal(host.id, null, "row") },
        ]
      : []),
    { label: t("host.files"), icon: Folder, run: () => openFiles(host.id) },
    ...dbs.map((d) => ({ label: d.name, icon: Database, run: () => openDatabase(d.id) })),
    ...(ssh ? [{ label: t("host.addDatabase"), icon: Plus, run: () => newDbForHost(host) }] : []),
    { label: t("notes.shell.title"), icon: NotebookText, run: () => ui.open("entityNotes", { kind: "host", entity: host }) },
    { separator: true },
    { label: t("common.edit"), icon: Pencil, run: () => ui.open("host", { value: host }) },
    {
      label: t("common.duplicate"),
      icon: Copy,
      // Secrets belong to a single record: the copy asks for its own.
      run: () =>
        ui.open("host", {
          value: { ...host, id: "", name: t("common.copyOf", { name: host.name }), auth: { ...newHost().auth, methods: host.auth.methods, keyPath: host.auth.keyPath } },
        }),
    },
    { label: t(host.favorite ? "common.unfavorite" : "common.favorite"), icon: Star, run: () => void toggleFavorite("host", host) },
    { label: t("host.disconnect"), icon: Unplug, disabled: !connected, run: () => void disconnectHost(host) },
    { separator: true },
    { label: t("common.delete"), icon: Trash2, danger: true, run: () => void deleteHost(host) },
  ];
}

export async function disconnectHost(host: Host) {
  const ok = await useUi().confirm({
    title: t("host.disconnectTitle", { name: host.name }),
    body: t("host.disconnectBody"),
    confirmLabel: t("host.disconnect"),
  });
  if (ok) await sshDisconnect(host.id);
}

export function databaseMenu(db: DbConnection): MenuItem[] {
  const ui = useUi();
  return [
    { label: t("db.open"), icon: Database, run: () => openDatabase(db.id) },
    { label: t("db.openBeside"), icon: Columns2, disabled: !canSplit(), run: () => openDatabase(db.id, "row") },
    { label: t("notes.shell.title"), icon: NotebookText, run: () => ui.open("entityNotes", { kind: "database", entity: db }) },
    ...(ENGINES[db.driver].dump
      ? [
          { separator: true },
          { label: t("dump.dump"), icon: ArrowDownToLine, run: () => ui.open("dumpRestore", { mode: "dump", connection: db }) },
          { label: t("dump.restore"), icon: ArrowUpFromLine, disabled: db.readOnly, run: () => ui.open("dumpRestore", { mode: "restore", connection: db }) },
        ]
      : []),
    { separator: true },
    { label: t("common.edit"), icon: Pencil, run: () => ui.open("database", { value: db }) },
    {
      label: t("common.duplicate"),
      icon: Copy,
      run: () => ui.open("database", { value: { ...db, id: "", name: t("common.copyOf", { name: db.name }), passwordSecretId: null } }),
    },
    { label: t(db.favorite ? "common.unfavorite" : "common.favorite"), icon: Star, run: () => void toggleFavorite("dbConnection", db) },
    { separator: true },
    { label: t("common.delete"), icon: Trash2, danger: true, run: () => void deleteDatabase(db) },
  ];
}
