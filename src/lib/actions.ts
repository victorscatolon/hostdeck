/** Actions shared by the deck, sidebar, palette and menus. */
import {
  ArrowDownToLine,
  ArrowUpFromLine,
  Columns2,
  Container,
  Copy,
  Database,
  Folder,
  Monitor,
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
import type { GroupScope } from "@/ipc/bindings/GroupScope";
import type { Host } from "@/ipc/bindings/Host";
import type { Snippet } from "@/ipc/bindings/Snippet";
import type { SnippetCall } from "@/ipc/bindings/SnippetCall";
import { serialPortSet, sshDisconnect, type EntityMap } from "@/ipc/commands";
import type { MenuItem } from "@/components/ui/types";
import { useApi } from "@/stores/api";
import { useContainers } from "@/stores/containers";
import { useConnections } from "@/stores/connections";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useTerminals } from "@/stores/terminals";
import { useUi } from "@/stores/ui";
import { hostRequestItem } from "./api/collections/actions";
import { openContainers } from "./containers/actions";
import { engineOfHost, terminalHostId } from "./containers/engine";
import { newDb, newDesktop, newHost, newTerminalConnection } from "./defaults";
import { ENGINES } from "./engines";
import { isSsh } from "./host";
import { leaves, type PaneSpec, type SplitDir } from "./layout";
import { paneInfo } from "./pane-info";
import { isAndroid } from "./platform";
import { connectionIcon, remoteIcon, type RemoteItem } from "./remote";
import { fillSnippet, snippetCredentials, snippetVars } from "./snippet";

const LOCAL_HOME: FileRef = { side: { type: "local" }, path: "" };
export const remoteRef = (hostId: string, path = ""): FileRef => ({ side: { type: "remote", hostId }, path });

export const openTerminal = (hostId: string, cwd: string | null = null, split?: SplitDir) =>
  useTabs().open({ kind: "terminal", source: { type: "ssh", hostId, cwd } }, split);
/** Without a profile, the default one. */
export const openLocalTerminal = (profile: string | null = null, cwd: string | null = null, split?: SplitDir) =>
  useTabs().open({ kind: "terminal", source: { type: "local", cwd, profile } }, split);
/** Every way of opening a local terminal: saved profiles first, then the shells of this computer. */
export function profileMenu(): MenuItem[] {
  if (isAndroid) return [];
  const { profiles, shells } = useTerminals();
  const item = ({ id, name }: { id: string; name: string }): MenuItem => ({ label: name, icon: SquareTerminal, run: () => openLocalTerminal(id) });
  return [...profiles.map(item), ...(profiles.length && shells?.length ? [{ separator: true }] : []), ...(shells ?? []).map(item)];
}
export const openFiles = (hostId: string | null, split?: SplitDir) =>
  useTabs().open({ kind: "files", left: LOCAL_HOME, right: hostId ? remoteRef(hostId) : LOCAL_HOME }, split);
/** An open file is shown again instead of opening twice. */
export function openEditor(file: FileRef, line?: number) {
  const tabs = useTabs();
  const open = line === undefined ? undefined : tabs.tabs.flatMap((x) => leaves(x.root)).find((l) => l.pane.kind === "editor" && JSON.stringify(l.pane.file) === JSON.stringify(file));
  if (!open) return tabs.open({ kind: "editor", file, ...(line && { line }) });
  tabs.focusLeaf(open.id, true);
  tabs.hooks.get(open.id)?.goTo?.(line!);
  return open.id;
}
export const openDatabase = (connectionId: string, split?: SplitDir) =>
  useTabs().open({ kind: "database", connectionId, queries: [] }, split);

export const openDesktop = (connectionId: string, split?: SplitDir) => useTabs().open({ kind: "desktop", connectionId }, split);
export const openConnection = (connectionId: string, split?: SplitDir) =>
  useTabs().open({ kind: "terminal", source: { type: "connection", connectionId } }, split);
export const openRemote = (item: RemoteItem, split?: SplitDir) => (item.kind === "desktop" ? openDesktop : openConnection)(item.id, split);

export const newDbForHost = (host: Host) =>
  useUi().open("database", {
    value: { ...newDb(), hostId: host.id, environment: host.environment, name: `${host.name} db` },
  });

/** The server usually only shows its screen to itself. */
export const newDesktopForHost = (host: Host) =>
  useUi().open("desktop", {
    value: { ...newDesktop(), hostId: host.id, address: "127.0.0.1", environment: host.environment, name: t("remote.host.name", { name: host.name }) },
  });

export async function toggleFavorite<K extends "host" | "dbConnection" | "remoteDesktop" | "terminalConnection">(kind: K, item: EntityMap[K]) {
  await useEntities().save(kind, { ...item, favorite: !item.favorite });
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
    (pane.kind === "terminal" && terminalHostId(pane.source) === id) ||
    refs.some((r) => r.side.type === "remote" && r.side.hostId === id)
  );
};

export async function deleteHost(host: Host) {
  const entities = useEntities();
  // The core does not delete in cascade: warn about what will stop working.
  const affected = [
    ...entities.lists.dbConnection.filter((d) => d.hostId === host.id).map((d) => d.name),
    ...(entities.remotesByHost.get(host.id) ?? []).map((r) => r.name),
    ...entities.lists.forward.filter((f) => f.hostId === host.id).map((f) => f.name),
    ...useApi().collections.filter((c) => c.hostId === host.id).map((c) => c.name),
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

export async function deleteRemote(item: RemoteItem) {
  const ok = await useUi().confirm({
    title: t("db.deleteTitle", { name: item.name }),
    body: t(`remote.${item.kind}.deleteBody`),
    confirmLabel: t("common.delete"),
    danger: true,
  });
  if (!ok) return;
  if (item.kind === "desktop") {
    await useEntities().remove("remoteDesktop", item.id);
    return useTabs().closeWhere((p) => p.kind === "desktop" && p.connectionId === item.id);
  }
  await useEntities().remove("terminalConnection", item.id);
  useTabs().closeWhere((p) => p.kind === "terminal" && p.source.type === "connection" && p.source.connectionId === item.id);
  // Only this computer knows the port: forgetting it is tidiness, not part of the deletion.
  if (item.value.kind === "serial") await serialPortSet(item.id, null).catch(() => undefined);
}

const GROUP_BODY: Record<GroupScope, string> = { host: "group.deleteBody", database: "group.deleteBodyDb", api: "group.deleteBodyApi", remote: "remote.group.deleteBody", credential: "project.deleteBody" };
export async function deleteGroup(group: Group) {
  const ok = await useUi().confirm({
    title: t("group.deleteTitle", { name: group.name }),
    body: t(GROUP_BODY[group.scope]),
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
  for (const d of entities.lists.remoteDesktop.filter((x) => x.groupId === group.id)) {
    await entities.save("remoteDesktop", { ...d, groupId: group.parentId });
  }
  for (const c of entities.lists.terminalConnection.filter((x) => x.groupId === group.id)) {
    await entities.save("terminalConnection", { ...c, groupId: group.parentId });
  }
  const api = useApi();
  for (const c of api.collections.filter((x) => x.groupId === group.id)) {
    await api.saveCollection({ ...c, groupId: group.parentId });
  }
  await entities.remove("group", group.id);
}

/** What the main click on a host opens. */
export const openHost = (host: Host) => (isSsh(host) ? openTerminal(host.id) : openFiles(host.id));

/** Typing in one terminal of the tab goes to all of them. Production asks first. */
export async function toggleSyncInput() {
  const tabs = useTabs();
  const { synced } = useTerminals();
  const { id, root } = tabs.active;
  if (synced.delete(id)) return;
  const panes = leaves(root).filter((l) => l.pane.kind === "terminal").map((l) => paneInfo(l.pane, l.id));
  if (panes.length < 2) return useUi().info(t("terminal.syncAlone"), t("terminal.syncAloneBody"));
  const production = panes.filter((p) => p.env === "production").map((p) => p.title);
  if (production.length && !(await useUi().confirm({ title: t("terminal.syncProduction"), body: t("terminal.syncProductionBody"), items: production, confirmLabel: t("terminal.syncStart"), danger: true }))) return;
  synced.add(id);
}

const canSplit = () => useTabs().activeId !== "deck";

export function hostMenu(host: Host): MenuItem[] {
  const ui = useUi();
  const dbs = useEntities().dbsByHost.get(host.id) ?? [];
  const remotes = useEntities().remotesByHost.get(host.id) ?? [];
  const connected = useConnections().stateOf(host.id) !== "disconnected";
  const ssh = isSsh(host);
  const engine = engineOfHost(useContainers().engines, host.id);
  return [
    ...(ssh
      ? [
          { label: t("host.terminal"), icon: SquareTerminal, run: () => openTerminal(host.id) },
          { label: t("host.terminalBeside"), icon: Columns2, disabled: !canSplit(), run: () => openTerminal(host.id, null, "row") },
        ]
      : []),
    { label: t("host.files"), icon: Folder, run: () => openFiles(host.id) },
    ...(engine ? [{ label: t("nav.containers"), icon: Container, run: () => openContainers(engine.source) }] : []),
    ...dbs.map((d) => ({ label: d.name, icon: Database, run: () => openDatabase(d.id) })),
    ...remotes.map((r) => ({ label: r.name, icon: remoteIcon(r), run: () => openRemote(r) })),
    ...(ssh ? [{ label: t("host.addDatabase"), icon: Plus, run: () => newDbForHost(host) }, { label: t("remote.host.add"), icon: Plus, run: () => newDesktopForHost(host) }, hostRequestItem(host)] : []),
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

export function newRemoteItems(groupId: string | null = null): MenuItem[] {
  const where = groupId ? "remote.group" : "remote";
  return [
    { label: t(`${where}.newDesktop`), icon: Monitor, run: () => useUi().open("desktop", { value: { ...newDesktop(), groupId } }) },
    { label: t(`${where}.newConnection`), icon: connectionIcon(undefined), run: () => useUi().open("terminalConnection", { value: { ...newTerminalConnection(), groupId } }) },
  ];
}

/** Secrets and serial ports belong to a single record: the copy asks for its own. */
export function editRemote(item: RemoteItem, copy = false) {
  const patch = { id: "", name: t("common.copyOf", { name: item.name }) };
  if (item.kind === "desktop") useUi().open("desktop", { value: copy ? { ...item.value, ...patch, passwordSecretId: null } : item.value });
  else useUi().open("terminalConnection", { value: copy ? { ...item.value, ...patch } : item.value });
}

export function remoteMenu(item: RemoteItem): MenuItem[] {
  const favorite = () => (item.kind === "desktop" ? toggleFavorite("remoteDesktop", item.value) : toggleFavorite("terminalConnection", item.value));
  return [
    { label: t(`remote.${item.kind}.open`), icon: remoteIcon(item), run: () => openRemote(item) },
    { label: t(`remote.${item.kind}.openBeside`), icon: Columns2, disabled: !canSplit(), run: () => openRemote(item, "row") },
    { separator: true },
    { label: t("common.edit"), icon: Pencil, run: () => editRemote(item) },
    { label: t("common.duplicate"), icon: Copy, run: () => editRemote(item, true) },
    { label: t(item.favorite ? "common.unfavorite" : "common.favorite"), icon: Star, run: () => void favorite() },
    { separator: true },
    { label: t("common.delete"), icon: Trash2, danger: true, run: () => void deleteRemote(item) },
  ];
}
