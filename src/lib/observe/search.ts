/** Names found in the sources, for the command palette. */
import { onScopeDispose, ref, shallowRef, watch } from "vue";
import type { FoundResource } from "@/ipc/bindings/FoundResource";
import type { ResourceKind } from "@/ipc/bindings/ResourceKind";
import type { SearchResult } from "@/ipc/bindings/SearchResult";
import type { ServiceLink } from "@/ipc/bindings/ServiceLink";
import { observeSearch, opCancel } from "@/ipc/commands";
import { score } from "@/lib/fuzzy";
import { newId } from "@/lib/layout";
import { webUrl } from "./explore";

export const MIN_TEXT = 2;
const PAUSE = 300;
const MAX_FOUND = 60;

const sourceId = (r: FoundResource) => (r.source.type === "source" ? r.source.sourceId : r.source.type === "host" ? r.source.hostId : r.source.connectionId);
export const foundKey = (r: FoundResource) => ["r", sourceId(r), r.resource.kind, r.resource.id, r.resource.environment].join("|");

/** With the same name, what opens here comes before what opens in the browser. */
const RANK: Record<ResourceKind, number> = { application: 0, container: 1, unit: 2, resource: 3, dashboard: 4 };

/**
 * The best names first. The same name in two sources stays twice; only a repetition inside one source goes away.
 * Dashboards of another tool need an address, and favourites are already among the local results.
 */
export function mergeFound(found: readonly FoundResource[], text: string, favorites: readonly ServiceLink[]): FoundResource[] {
  const saved = new Set(favorites.map((f) => [f.sourceId, f.service, f.environment].join("|")));
  const seen = new Set<string>();
  return found
    .filter((r) => {
      const key = foundKey(r);
      if (seen.has(key)) return false;
      seen.add(key);
      if (r.resource.kind === "dashboard") return webUrl(r.resource.url) !== null;
      return r.resource.kind !== "application" || !saved.has([sourceId(r), r.resource.id, r.resource.environment].join("|"));
    })
    .map((r) => ({ r, s: score(text, r.resource.name) }))
    .sort((a, b) => b.s - a.s || RANK[a.r.resource.kind] - RANK[b.r.resource.kind] || a.r.resource.name.localeCompare(b.r.resource.name) || a.r.sourceName.localeCompare(b.r.sourceName))
    .slice(0, MAX_FOUND)
    .map((x) => x.r);
}

/** Asks after a pause in typing. Results never belong to another text. */
export function useSourceSearch(text: () => string, enabled: () => boolean) {
  const result = shallowRef<SearchResult | null>(null);
  const searching = ref(false);
  /** The search as a whole failed, not one of the sources. */
  const failed = ref(false);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let current: string | null = null;

  function stop() {
    clearTimeout(timer);
    const id = current;
    current = null;
    searching.value = false;
    if (id) void opCancel(id).catch(() => undefined);
  }
  async function ask(query: string) {
    const id = newId();
    current = id;
    try {
      const found = await observeSearch(query, id);
      if (current === id) result.value = found;
    } catch {
      if (current === id) failed.value = true;
    } finally {
      if (current === id) {
        current = null;
        searching.value = false;
      }
    }
  }
  watch(
    () => (enabled() ? text().trim() : ""),
    (query) => {
      stop();
      result.value = null;
      failed.value = false;
      if (query.length < MIN_TEXT) return;
      searching.value = true;
      timer = setTimeout(() => void ask(query), PAUSE);
    },
    { immediate: true, flush: "sync" },
  );
  onScopeDispose(stop);
  return { result, searching, failed };
}
