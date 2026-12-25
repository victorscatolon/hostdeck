/** What is done with containers, images, volumes and networks: confirmation, progress and result of each item. */
import { t } from "@/i18n";
import type { ContainerAction } from "@/ipc/bindings/ContainerAction";
import type { ContainerItem } from "@/ipc/bindings/ContainerItem";
import type { ContainerOutcome } from "@/ipc/bindings/ContainerOutcome";
import type { ContainerResourceKind } from "@/ipc/bindings/ContainerResourceKind";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import { containerAction, containerResourceRemove } from "@/ipc/commands";
import { isCode } from "@/lib/errors";
import { useContainers, type ContainerFailure } from "@/stores/containers";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { placeName, sourceEnv } from "./labels";
import { accepts, asksFirst, isAlive, type ActionType } from "./list";
import { shortId, type ResourceRow } from "./resources";

const failuresOf = (outcomes: ContainerOutcome[], nameOf: (id: string) => string): ContainerFailure[] =>
  outcomes.flatMap(({ id, error }) => (error ? [{ id, name: nameOf(id), error }] : []));

function confirmAction(source: ContainerSource, items: ContainerItem[], type: ActionType, project: string | null) {
  const production = sourceEnv(source) === "production";
  const name = project ?? items[0].name;
  const body = [
    production && t("containers.confirm.production", { name: placeName(source) }),
    type === "remove" && items.some(isAlive) && t("containers.confirm.forced"),
    type === "remove" && t("containers.confirm.volumesStay"),
    type === "stop" && t("containers.confirm.stopBody"),
    type === "restart" && t("containers.confirm.restartBody"),
  ];
  return useUi().confirm({
    title: t(`containers.confirm.${type}`, { name }),
    body: body.filter(Boolean).join(" "),
    items: items.length > 1 ? items.map((c) => c.name) : undefined,
    confirmLabel: t(`containers.action.${type}`),
    danger: type === "remove" || production,
  });
}

/** Acts on those that accept it. `null` when nothing was done; otherwise the items that failed. */
export async function actOn(source: ContainerSource, wanted: ContainerItem[], type: ActionType, project: string | null = null): Promise<ContainerFailure[] | null> {
  const { busy } = useContainers();
  const targets = () => wanted.filter((c) => accepts(c, type) && !busy.has(c.id));
  let items = targets();
  if (!items.length) return null;
  let confirmed = asksFirst(type, sourceEnv(source));
  if (confirmed && !(await confirmAction(source, items, type, project))) return null;
  // Something else may have started with one of them while the question was open.
  items = targets();
  if (!items.length) return null;
  const ids = items.map((c) => c.id);
  const action: ContainerAction = type === "remove" ? { type, force: items.some(isAlive) } : { type };
  for (const id of ids) busy.set(id, type);
  try {
    let outcomes: ContainerOutcome[];
    try {
      outcomes = await containerAction(source, ids, action, confirmed);
    } catch (e) {
      // The host may have become a production one on another device.
      if (confirmed || !isCode(e, "confirmationRequired")) throw e;
      confirmed = await confirmAction(source, items, type, project);
      if (!confirmed) return null;
      outcomes = await containerAction(source, ids, action, true);
    }
    return failuresOf(outcomes, (id) => items.find((c) => c.id === id)?.name ?? shortId(id));
  } finally {
    for (const id of ids) busy.delete(id);
  }
}

export const resourceName = (r: ResourceRow) => r.name || t("containers.unnamed", { id: shortId(r.id) });

export function confirmRemoval(source: ContainerSource, kind: ContainerResourceKind, rows: ResourceRow[]): Promise<boolean> {
  const production = sourceEnv(source) === "production";
  return useUi().confirm({
    title: rows.length === 1 ? t("containers.confirm.remove", { name: resourceName(rows[0]) }) : t(`containers.resource.${kind}.removeTitle`, { n: rows.length }, rows.length),
    body: [production && t("containers.confirm.production", { name: placeName(source) }), t(`containers.resource.${kind}.removeBody`)].filter(Boolean).join(" "),
    items: rows.length > 1 ? rows.map(resourceName) : undefined,
    confirmLabel: t("containers.action.remove"),
    danger: true,
  });
}
/** Exactly these, which the user has already confirmed. */
export const removeResources = async (source: ContainerSource, kind: ContainerResourceKind, rows: ResourceRow[]) =>
  failuresOf(await containerResourceRemove(source, kind, rows.map((r) => r.id)), (id) => {
    const row = rows.find((r) => r.id === id);
    return row ? resourceName(row) : shortId(id);
  });

export const openContainerTerminal = (source: ContainerSource, item: ContainerItem) =>
  useTabs().open({ kind: "terminal", source: { type: "container", source, containerId: item.id, name: item.name } });
export function openContainers(source: ContainerSource) {
  useContainers().select(source);
  useTabs().openSingleton("containers");
}
