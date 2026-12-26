/** What can be opened to the agents, by area, and the icons of the log. */
import { Braces, ChartLine, Database, DatabaseZap, FileInput, FileText, Eye, KeySquare, LayoutDashboard, NotebookText, SquareKanban, Pencil, ArrowLeftRight, Search, Send, Server, SquareTerminal, TextSearch, Trash2 } from "@lucide/vue";
import type { Component } from "vue";
import type { Environment } from "@/ipc/bindings/Environment";
import type { McpAccess } from "@/ipc/bindings/McpAccess";
import type { McpAction } from "@/ipc/bindings/McpAction";
import type { McpArea } from "@/ipc/bindings/McpArea";
import type { McpConfig } from "@/ipc/bindings/McpConfig";
import { useApi } from "@/stores/api";
import { useEntities } from "@/stores/entities";
import { useNotes } from "@/stores/notes";
import { hostAddress } from "@/lib/host";

export const AREAS: McpArea[] = ["hosts", "databases", "credentials", "notes", "apis", "dashboards", "boards", "sources"];
/** The same as `McpArea::writable`, in the core. */
export const writable = (area: McpArea) => area !== "credentials" && area !== "sources";

export const AREA_ICONS: Record<McpArea, Component> = { hosts: Server, databases: Database, credentials: KeySquare, notes: NotebookText, apis: Braces, dashboards: LayoutDashboard, boards: SquareKanban, sources: ChartLine };
export const ACTION_ICONS: Record<McpAction, Component> = {
  read: Eye, write: Pencil, delete: Trash2, search: Search, query: TextSearch, execute: DatabaseZap, command: SquareTerminal,
  fileRead: FileText, fileWrite: FileInput, transfer: ArrowLeftRight, secret: KeySquare, send: Send,
};

export interface AreaItem {
  id: string;
  name: string;
  detail: string;
  env: Environment;
  /** The connection itself does not write, whatever is chosen here. */
  readOnly?: boolean;
}

export function itemsOf(area: McpArea): AreaItem[] {
  const entities = useEntities();
  const plain = (list: { id: string; name: string }[]): AreaItem[] => list.map(({ id, name }) => ({ id, name, detail: "", env: "none" }));
  switch (area) {
    case "hosts":
      return entities.lists.host.map((h) => ({ id: h.id, name: h.name, detail: hostAddress(h, entities.userOf(h)), env: h.environment }));
    case "databases":
      return entities.lists.dbConnection.map((d) => {
        const host = d.hostId ? entities.hostById.get(d.hostId) : undefined;
        return { id: d.id, name: d.name, detail: d.filePath ?? [d.address, d.database].filter(Boolean).join(" / "), env: d.environment === "none" ? (host?.environment ?? "none") : d.environment, readOnly: d.readOnly };
      });
    case "credentials":
      return entities.lists.credential.map((c) => ({ id: c.id, name: c.name, detail: [c.username, c.url].filter(Boolean).join(" · "), env: "none" }));
    case "notes":
      return plain(useNotes().notebooks);
    case "apis":
      return useApi().collections.map((c) => ({ id: c.id, name: c.name, detail: "", env: c.environment }));
    case "dashboards":
      return plain(entities.lists.dashboard);
    case "boards":
      return entities.lists.boardLink.map((b) => ({ id: b.id, name: b.name, detail: entities.lists.boardAccount.find((a) => a.id === b.accountId)?.name ?? "", env: "none" }));
    case "sources":
      return entities.lists.observeSource.map((s) => ({ id: s.id, name: s.name, detail: s.url, env: s.environment }));
  }
}

/** A copy of the configuration with the access of these items changed. */
export function withAccess(config: McpConfig, area: McpArea, ids: string[], access: McpAccess | null): McpConfig {
  const items = { ...config.grants[area] };
  for (const id of ids) {
    if (access) items[id] = access;
    else delete items[id];
  }
  return { ...config, grants: { ...config.grants, [area]: items } };
}
