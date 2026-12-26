import { Activity, ArrowLeftRight, Bot, Braces, ChartLine, CircleDot, Container, Database, FileText, Folder, GitMerge, GitPullRequest, IdCard, KeySquare, LayoutDashboard, LayoutGrid, ListChecks, Monitor, Network, NotebookText, Paperclip, RefreshCw, ScrollText, Settings, Shapes, SquareKanban, SquareTerminal, Table2, Waypoints } from "@lucide/vue";
import type { Component } from "vue";
import { t } from "@/i18n";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import type { Environment } from "@/ipc/bindings/Environment";
import type { FileSide } from "@/ipc/bindings/FileSide";
import { useApi } from "@/stores/api";
import { useContainers } from "@/stores/containers";
import { useEntities } from "@/stores/entities";
import { useNotes } from "@/stores/notes";
import { useTerminals } from "@/stores/terminals";
import { sourceHostId } from "./containers/engine";
import { sourceEnv as engineEnv, sourceName as engineName } from "./containers/labels";
import { hostAddress } from "./host";
import type { PaneSpec } from "./layout";
import { sourceEnv, sourceHost, sourceTitle } from "./observe/sources";
import { baseName } from "./paths";
import { isAndroid } from "./platform";
import { connectionAddress, connectionIcon, desktopAddress } from "./remote";

export interface PaneInfo {
  icon: Component;
  title: string;
  subtitle: string;
  env: Environment;
  hostId: string | null;
}

export const sideName = (side: FileSide) =>
  side.type === "local" ? t(isAndroid ? "device.local" : "files.local") : (useEntities().hostById.get(side.hostId)?.name ?? t("host.missing"));

const NOTE_ICONS = { markdown: NotebookText, canvas: Shapes, base: Table2 };
/** Icon of each page, the same in the rail and in the tab. */
export const ICONS = { git: GitMerge, deck: LayoutGrid, terminals: SquareTerminal, apis: Braces, tunnels: Network, containers: Container, snippets: ScrollText, dashboards: LayoutDashboard, boards: SquareKanban, credentials: KeySquare, identities: IdCard, agents: Bot, sync: RefreshCw, settings: Settings };

/** With the id of the pane, a local terminal shows the folder it is in. */
export function paneInfo(pane: PaneSpec, leafId?: string): PaneInfo {
  const entities = useEntities();
  const base = { subtitle: "", env: "none" as Environment, hostId: null };
  switch (pane.kind) {
    case "terminal": {
      const terminals = useTerminals();
      const live = leafId ? terminals.live.get(leafId) : undefined;
      if (pane.source.type === "local") {
        const name = terminals.nameOf(pane.source.profile ?? null) ?? live?.shell?.name ?? null;
        const title = (leafId && terminals.titleOf(leafId)) || name || t("terminal.local");
        return { ...base, icon: SquareTerminal, title, subtitle: [name !== title && name, live?.cwd, live?.branch].filter(Boolean).join(" · ") };
      }
      if (pane.source.type === "connection") {
        const connection = entities.connectionById.get(pane.source.connectionId);
        return { ...remoteInfo(connection, connection && connectionAddress(connection)), icon: connectionIcon(connection), title: connection?.name ?? t("remote.connection.missing") };
      }
      if (pane.source.type === "container") {
        const { source, name } = pane.source;
        return { icon: SquareTerminal, title: name, subtitle: engineName(source), env: engineEnv(source), hostId: sourceHostId(source) };
      }
      const host = entities.hostById.get(pane.source.hostId);
      return {
        icon: SquareTerminal,
        title: host?.name ?? t("host.missing"),
        subtitle: host ? hostAddress(host, entities.userOf(host)) : "",
        env: entities.hostEnv(pane.source.hostId),
        hostId: pane.source.hostId,
      };
    }
    case "desktop": {
      const desktop = entities.desktopById.get(pane.connectionId);
      return { ...remoteInfo(desktop, desktop && desktopAddress(desktop)), icon: Monitor, title: desktop?.name ?? t("remote.desktop.missing") };
    }
    case "files": {
      const sides = [pane.left.side, pane.right.side];
      const remotes = sides.flatMap((s) => (s.type === "remote" ? [s.hostId] : []));
      return {
        icon: remotes.length === 2 ? ArrowLeftRight : Folder,
        title: remotes.length ? remotes.map((id) => entities.hostById.get(id)?.name ?? t("host.missing")).join(" / ") : t("files.title"),
        subtitle: "",
        env: remotes.some((id) => entities.hostEnv(id) === "production") ? "production" : entities.hostEnv(remotes.at(-1) ?? null),
        hostId: remotes.at(-1) ?? null,
      };
    }
    case "editor": {
      const { side, path } = pane.file;
      const hostId = side.type === "remote" ? side.hostId : null;
      return { icon: FileText, title: baseName(path), subtitle: `${sideName(side)}:${path}`, env: entities.hostEnv(hostId), hostId };
    }
    case "note": {
      const note = useNotes().noteById.get(pane.noteId);
      const folder = note?.path.split("/").slice(0, -1).join(" / ") ?? "";
      return { ...base, icon: note ? NOTE_ICONS[note.format] : FileText, title: note?.name ?? (useNotes().loaded ? t("notes.shell.missing") : ""), subtitle: folder };
    }
    case "noteGraph":
      return { ...base, icon: Waypoints, title: t("notes.shell.graph"), subtitle: (pane.noteId && useNotes().noteById.get(pane.noteId)?.name) ?? "" };
    case "noteFile": {
      const file = useNotes().fileById.get(pane.fileId);
      return { ...base, icon: Paperclip, title: file?.name ?? t("notes.shell.missing") };
    }
    case "issue":
    case "pull":
      return { ...base, icon: pane.kind === "issue" ? CircleDot : GitPullRequest, title: pane.title || `${pane.project} ${pane.number}`, subtitle: pane.project, hostId: null };
    case "dashboard":
      return { ...base, icon: LayoutDashboard, title: entities.dashboardById.get(pane.dashboardId)?.name ?? t("observe.dashboard.missing") };
    case "board": {
      const link = entities.lists.boardLink.find((l) => l.id === pane.linkId);
      const account = link && entities.lists.boardAccount.find((a) => a.id === link.accountId);
      return { ...base, icon: SquareKanban, title: link?.name ?? (entities.loaded ? t("boards.board.missing") : ""), subtitle: account?.name ?? "" };
    }
    case "card":
      return { ...base, icon: SquareKanban, title: pane.title || t("palette.type.card"), subtitle: entities.lists.boardAccount.find((a) => a.id === pane.accountId)?.name ?? "" };
    case "explore":
      return { ...base, icon: ChartLine, title: t("observe.explore.title"), subtitle: pane.source ? sourceTitle(pane.source) : "", env: sourceEnv(pane.source), hostId: sourceHost(pane.source) };
    case "service":
      return { ...base, icon: Activity, title: pane.name, subtitle: sourceTitle(pane.source), env: pane.environment === "production" ? "production" : sourceEnv(pane.source), hostId: sourceHost(pane.source) };
    case "database": {
      const db = entities.dbById.get(pane.connectionId);
      const host = db?.hostId ? entities.hostById.get(db.hostId) : undefined;
      return {
        icon: Database,
        title: db?.name ?? t("db.missing"),
        subtitle: db ? dbAddress(dbTarget(db), host?.name) : "",
        env: entities.dbEnv(pane.connectionId),
        hostId: db?.hostId ?? null,
      };
    }
    case "api":
    case "apiRun": {
      const api = useApi();
      const { collectionId } = pane;
      const collection = api.collectionById.get(collectionId);
      const host = api.hostOf(collectionId);
      const via = host && t("db.via", { host: host.name });
      return {
        icon: pane.kind === "api" ? Braces : ListChecks,
        title: collection ? (pane.kind === "api" ? collection.name : t("api.shell.runner.paneTitle", { name: collection.name })) : api.loaded ? t("api.shell.missing") : "",
        subtitle: [api.activeEnvironment(collectionId)?.name, via].filter(Boolean).join(" · "),
        env: api.envOf(collectionId),
        hostId: host?.id ?? null,
      };
    }
    case "containers": {
      const source = useContainers().current;
      const page = { ...base, icon: ICONS.containers, title: t("nav.containers") };
      return source ? { ...page, subtitle: engineName(source), env: engineEnv(source), hostId: sourceHostId(source) } : page;
    }
    default:
      return { ...base, icon: ICONS[pane.kind], title: t(`nav.${pane.kind}`) };
  }
}

function remoteInfo(item: { hostId: string | null; environment: Environment } | undefined, address = "") {
  const { hostById, envThrough } = useEntities();
  const hostId = item?.hostId ?? null;
  return { subtitle: dbAddress(address, hostId ? hostById.get(hostId)?.name : undefined), env: envThrough(item), hostId };
}
/** A connection string has its own ports. */
export const dbTarget = (db: DbConnection) => (db.driver === "sqlite" ? (db.filePath ?? "") : db.address.includes("://") ? db.address : `${db.address}:${db.port}`);
export const dbAddress = (address: string, via?: string) => (via ? `${address} ${t("db.via", { host: via })}` : address);
