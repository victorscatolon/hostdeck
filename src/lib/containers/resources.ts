/** Images, volumes and networks as rows of the same list. */
import type { ContainerResourceKind } from "@/ipc/bindings/ContainerResourceKind";
import type { ContainerResources } from "@/ipc/bindings/ContainerResources";

export interface ResourceRow {
  /** What the core receives to remove it. */
  id: string;
  /** Empty in an image without a name. */
  name: string;
  /** Other names of an image, or the driver. */
  detail: string;
  size: number | null;
  createdAt: number | null;
  project: string | null;
  inUse: boolean;
  builtIn: boolean;
}

export const shortId = (id: string) => id.replace(/^sha256:/, "").slice(0, 12);
const byName = (a: ResourceRow, b: ResourceRow) => Number(!a.name) - Number(!b.name) || a.name.localeCompare(b.name, undefined, { numeric: true });

export function resourceRows(all: ContainerResources, kind: ContainerResourceKind): ResourceRow[] {
  const none = { size: null, createdAt: null, project: null, builtIn: false };
  const rows =
    kind === "image"
      ? all.images.map((i): ResourceRow => ({ ...none, id: i.id, name: i.tags[0] ?? "", detail: i.tags.slice(1).join(", "), size: i.size, createdAt: i.createdAt, inUse: i.inUse }))
      : kind === "volume"
        ? all.volumes.map((v): ResourceRow => ({ ...none, id: v.name, name: v.name, detail: v.driver, createdAt: v.createdAt, project: v.project, inUse: v.inUse }))
        : all.networks.map((n): ResourceRow => ({ ...none, id: n.id, name: n.name, detail: n.driver, project: n.project, inUse: n.inUse, builtIn: n.builtIn }));
  return rows.sort(byName);
}
/** The core never forces, so what is in use cannot go. */
export const removable = (r: ResourceRow) => !r.inUse && !r.builtIn;
export const totalSize = (rows: readonly ResourceRow[]) => rows.reduce((sum, r) => sum + (r.size ?? 0), 0);
export function filterRows(rows: readonly ResourceRow[], search: string): ResourceRow[] {
  const words = search.toLowerCase().split(/\s+/).filter(Boolean);
  return rows.filter((r) => {
    const text = `${r.name} ${r.detail} ${r.project ?? ""} ${shortId(r.id)}`.toLowerCase();
    return words.every((w) => text.includes(w));
  });
}
