/** Saved format of the workspaces. The core treats it as opaque, so the validation is here. */
import type { FileRef } from "@/ipc/bindings/FileRef";
import type { JsonValue } from "@/ipc/bindings/serde_json/JsonValue";
import { parseObserveQuery, parseSourceRef } from "./observe/parse";
import type { ContainerPlace } from "@/ipc/bindings/ContainerPlace";
import type { TerminalSource } from "@/ipc/commands";
import { parseApiRequest } from "./api/collections/defaults";
import { leaf, newId, type LayoutNode, type OpenRequest, type PaneSpec, type QueryDraft } from "./layout";

export interface SavedTab {
  root: LayoutNode;
}
export interface SavedLayout {
  version: 1;
  active: number;
  tabs: SavedTab[];
}

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === "object" && v !== null && !Array.isArray(v);
const str = (v: unknown): v is string => typeof v === "string";

function parseRef(v: unknown): FileRef | null {
  if (!isObj(v) || !str(v.path) || !isObj(v.side)) return null;
  if (v.side.type === "local") return { side: { type: "local" }, path: v.path };
  if (v.side.type === "remote" && str(v.side.hostId)) {
    return { side: { type: "remote", hostId: v.side.hostId }, path: v.path };
  }
  return null;
}

function parsePlace(v: unknown): ContainerPlace | null {
  if (!isObj(v)) return null;
  if (v.type === "local") return { type: "local" };
  if (v.type === "wsl") return str(v.distro) ? { type: "wsl", distro: v.distro } : null;
  return v.type === "host" && str(v.hostId) ? { type: "host", hostId: v.hostId } : null;
}

function parseSource(v: unknown): TerminalSource | null {
  if (!isObj(v)) return null;
  const cwd = str(v.cwd) ? v.cwd : null;
  if (v.type === "local") return { type: "local", cwd, profile: str(v.profile) ? v.profile : null };
  if (v.type === "connection") return str(v.connectionId) ? { type: "connection", connectionId: v.connectionId } : null;
  if (v.type === "container") {
    const place = isObj(v.source) ? parsePlace(v.source.place) : null;
    const engine = isObj(v.source) ? v.source.engine : null;
    if (!place || (engine !== "docker" && engine !== "podman") || !str(v.containerId)) return null;
    return { type: "container", source: { place, engine }, containerId: v.containerId, name: str(v.name) ? v.name : v.containerId.slice(0, 12) };
  }
  return v.type === "ssh" && str(v.hostId) ? { type: "ssh", hostId: v.hostId, cwd } : null;
}

function parsePane(v: unknown): PaneSpec | null {
  if (!isObj(v)) return null;
  switch (v.kind) {
    case "terminals":
    case "apis":
    case "tunnels":
    case "containers":
    case "snippets":
    case "dashboards":
    case "boards":
    case "git":
    case "credentials":
    case "identities":
    case "agents":
    case "sync":
    case "settings":
      return { kind: v.kind };
    case "terminal": {
      const source = parseSource(v.source);
      return source && { kind: "terminal", source };
    }
    case "desktop":
      return str(v.connectionId) ? { kind: "desktop", connectionId: v.connectionId } : null;
    case "files": {
      const left = parseRef(v.left);
      const right = parseRef(v.right);
      return left && right && { kind: "files", left, right };
    }
    case "editor": {
      const file = parseRef(v.file);
      return file && { kind: "editor", file };
    }
    case "note":
      return str(v.noteId) ? { kind: "note", noteId: v.noteId, mode: v.mode === "source" || v.mode === "read" ? v.mode : "live" } : null;
    case "noteGraph":
      return str(v.notebookId) ? { kind: "noteGraph", notebookId: v.notebookId, noteId: str(v.noteId) ? v.noteId : null } : null;
    case "noteFile":
      return str(v.fileId) ? { kind: "noteFile", fileId: v.fileId } : null;
    case "pull":
    case "issue":
      return str(v.accountId) && str(v.project) && typeof v.number === "number" ? { kind: v.kind, accountId: v.accountId, project: v.project, number: v.number, title: str(v.title) ? v.title : "" } : null;
    case "dashboard":
      return str(v.dashboardId) ? { kind: "dashboard", dashboardId: v.dashboardId } : null;
    case "board":
      return str(v.linkId) ? { kind: "board", linkId: v.linkId } : null;
    case "card":
      return str(v.accountId) && str(v.boardId) && str(v.cardId) ? { kind: "card", accountId: v.accountId, boardId: v.boardId, cardId: v.cardId, title: str(v.title) ? v.title : "" } : null;
    case "explore":
      return { kind: "explore", source: parseSourceRef(v.source), query: parseObserveQuery(v.query), minutes: typeof v.minutes === "number" ? v.minutes : undefined };
    case "service": {
      const source = parseSourceRef(v.source);
      return source && str(v.service) ? { kind: "service", source, service: v.service, name: str(v.name) ? v.name : v.service, environment: str(v.environment) ? v.environment : "" } : null;
    }
    case "database": {
      if (!str(v.connectionId)) return null;
      const queries: QueryDraft[] = (Array.isArray(v.queries) ? v.queries : []).filter(isObj).map((q) => ({
        title: str(q.title) ? q.title : "",
        sql: str(q.sql) ? q.sql : "",
        savedQueryId: str(q.savedQueryId) ? q.savedQueryId : null,
      }));
      return { kind: "database", connectionId: v.connectionId, queries };
    }
    case "api": {
      const { collectionId } = v;
      if (!str(collectionId)) return null;
      const open = (Array.isArray(v.open) ? v.open : []).filter(isObj).flatMap((o): OpenRequest[] => {
        const draft = parseApiRequest(o.draft, collectionId);
        if (!str(o.requestId) && !draft) return [];
        return [{ requestId: str(o.requestId) ? o.requestId : null, ...(draft && { draft }) }];
      });
      const active = typeof v.active === "number" ? Math.max(0, Math.min(Math.trunc(v.active), open.length - 1)) : 0;
      return { kind: "api", collectionId, open, active };
    }
    case "apiRun": {
      if (!str(v.collectionId)) return null;
      const items = (Array.isArray(v.items) ? v.items : []).filter(isObj).flatMap((i) => (str(i.id) ? [{ id: i.id, folder: i.folder === true }] : []));
      return { kind: "apiRun", collectionId: v.collectionId, items };
    }
    default:
      return null;
  }
}

/** Invalid panes vanish and the tree adjusts, instead of the whole workspace failing. */
function parseNode(v: unknown, depth = 0): LayoutNode | null {
  if (!isObj(v) || depth > 12) return null;
  if (v.type === "leaf") {
    const pane = parsePane(v.pane);
    return pane && leaf(pane);
  }
  if (v.type !== "split" || !Array.isArray(v.children)) return null;
  const sizes = Array.isArray(v.sizes) ? v.sizes : [];
  const kept = v.children.flatMap((c, i) => {
    const node = parseNode(c, depth + 1);
    const size: unknown = sizes[i];
    return node ? [{ node, size: typeof size === "number" && size > 0 ? size : 1 / (v.children as []).length }] : [];
  });
  if (kept.length === 0) return null;
  if (kept.length === 1) return kept[0].node;
  const total = kept.reduce((a, k) => a + k.size, 0);
  return {
    type: "split",
    id: newId(),
    dir: v.dir === "col" ? "col" : "row",
    sizes: kept.map((k) => k.size / total),
    children: kept.map((k) => k.node),
  };
}

export function parseLayout(v: unknown): SavedLayout | null {
  if (!isObj(v) || v.version !== 1 || !Array.isArray(v.tabs)) return null;
  const tabs = v.tabs.flatMap((t) => {
    const root = isObj(t) ? parseNode(t.root) : null;
    return root ? [{ root }] : [];
  });
  const active = typeof v.active === "number" ? Math.min(Math.max(-1, Math.trunc(v.active)), tabs.length - 1) : 0;
  return { version: 1, active, tabs };
}

export const toJson = (layout: SavedLayout): JsonValue => JSON.parse(JSON.stringify(layout)) as JsonValue;
