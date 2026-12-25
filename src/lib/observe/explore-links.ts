/** Applications kept in the vault and the sources that can continue an investigation. */
import type { ServiceLink } from "@/ipc/bindings/ServiceLink";
import type { Signal } from "@/ipc/bindings/Signal";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import { isSsh } from "@/lib/host";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { findLink } from "./explore";
import { capabilitiesFor } from "./explore-query";
import { newQuery } from "./parse";
import { sameSource } from "./sources";

/** Creates the record on the first change and deletes it when there is nothing left to remember. */
export async function linkService(sourceId: string, service: string, environment: string, patch: { hostId?: string | null; favorite?: boolean; name?: string }) {
  const entities = useEntities();
  const saved = findLink(entities.lists.serviceLink, { type: "source", sourceId }, service, environment);
  const base: ServiceLink = saved ?? { id: "", name: service, sourceId, service, environment, hostId: null, favorite: false };
  const next = { ...base, ...patch, name: patch.name || base.name };
  if (next.hostId || next.favorite) await entities.save("serviceLink", next);
  else if (saved) await entities.remove("serviceLink", saved.id);
}

/** Saved sources and SSH hosts, in the order they are offered. */
export function allSources(): SourceRef[] {
  const { lists } = useEntities();
  return [...lists.observeSource.map((s): SourceRef => ({ type: "source", sourceId: s.id })), ...lists.host.filter(isSsh).map((h): SourceRef => ({ type: "host", hostId: h.id }))];
}
export const sourcesWith = (signal: Signal) => allSources().filter((s) => capabilitiesFor(s)?.signals.includes(signal));
/** Those that open a trace by its id, the one it came from first. */
export function traceSources(from: SourceRef): SourceRef[] {
  const able = allSources().filter((s) => capabilitiesFor(s)?.trace);
  return [...able.filter((s) => sameSource(s, from)), ...able.filter((s) => !sameSource(s, from))];
}

export interface ExploreFilters {
  service?: string;
  environment?: string;
  text?: string;
}
export const openExplore = (source: SourceRef | null, signal: Signal, filters: ExploreFilters = {}, minutes?: number) => {
  const query = newQuery(signal);
  return useTabs().open({ kind: "explore", source, query: { ...query, filters: { ...query.filters, ...filters } }, ...(minutes && { minutes }) });
};
