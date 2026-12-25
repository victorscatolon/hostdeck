/** Rules of the container list, without interface. */
import type { ContainerAction } from "@/ipc/bindings/ContainerAction";
import type { ContainerItem } from "@/ipc/bindings/ContainerItem";
import type { ContainerPlace } from "@/ipc/bindings/ContainerPlace";
import type { ContainerPort } from "@/ipc/bindings/ContainerPort";
import type { Environment } from "@/ipc/bindings/Environment";

export type ActionType = ContainerAction["type"];

/** Has processes, even if paused or between two attempts. */
export const isAlive = ({ state }: ContainerItem) => state === "running" || state === "paused" || state === "restarting";
/** What each action applies to. Restarting a project leaves alone what had already ended, such as a migration. */
export function accepts(item: ContainerItem, action: ActionType): boolean {
  if (item.state === "removing") return false;
  if (action === "remove") return true;
  return action === "start" ? !isAlive(item) : isAlive(item);
}

export interface ProjectGroup {
  /** `null`: those without a project. */
  project: string | null;
  /** The ones that pass the filter. */
  items: ContainerItem[];
  /** All of them: what the actions and the counts of the project are about. */
  all: ContainerItem[];
}
const byName = (a: string, b: string) => a.localeCompare(b, undefined, { numeric: true });
const labelOf = (c: ContainerItem) => c.service ?? c.name;

/** Projects in alphabetical order, and at the end the containers without one. */
export function groupContainers(items: readonly ContainerItem[], search = "", onlyRunning = false): ProjectGroup[] {
  const words = search.toLowerCase().split(/\s+/).filter(Boolean);
  const passes = (c: ContainerItem) => {
    if (onlyRunning && !isAlive(c)) return false;
    const text = [c.name, c.service, c.project, c.image, c.id.slice(0, 12), ...c.ports.map((p) => p.publicPort ?? "")].join(" ").toLowerCase();
    return words.every((w) => text.includes(w));
  };
  const groups = new Map<string | null, ContainerItem[]>();
  for (const c of items) {
    const key = c.project || null;
    const list = groups.get(key);
    if (list) list.push(c);
    else groups.set(key, [c]);
  }
  return [...groups]
    .sort(([a], [b]) => (a === null ? 1 : b === null ? -1 : byName(a, b)))
    .map(([project, list]) => {
      const all = list.sort((a, b) => byName(labelOf(a), labelOf(b)) || byName(a.name, b.name));
      return { project, all, items: all.filter(passes) };
    })
    .filter((g) => g.items.length);
}

export interface PortView {
  key: string;
  label: string;
  /** Page on this computer; `null` when it cannot be opened from here. */
  url: string | null;
  published: boolean;
}
const ANYWHERE = new Set(["", "0.0.0.0", "::", "127.0.0.1", "::1"]);
/** One per port: the engines repeat it for IPv4 and IPv6. The published ones first. */
export function portViews(ports: readonly ContainerPort[], place: ContainerPlace): PortView[] {
  const views = new Map<string, PortView>();
  for (const p of ports) {
    const published = p.publicPort !== null;
    const suffix = p.protocol === "tcp" ? "" : `/${p.protocol}`;
    const elsewhere = published && !ANYWHERE.has(p.address ?? "") && /^\d+(\.\d+){3}$/.test(p.address!) ? p.address : null;
    const label = published ? `${elsewhere ? `${elsewhere}:` : ""}${p.publicPort}→${p.privatePort}${suffix}` : `${p.privatePort}${suffix}`;
    const url = published && p.protocol === "tcp" && place.type !== "host" ? `http://${elsewhere ?? "localhost"}:${p.publicPort}` : null;
    views.set(label, { key: label, label, url, published });
  }
  return [...views.values()].sort((a, b) => Number(b.published) - Number(a.published) || byName(a.label, b.label));
}

/** The same rule as the core: removing always asks, stopping and restarting only in production. */
export const asksFirst = (action: ActionType, env: Environment) => action === "remove" || (env === "production" && action !== "start");
