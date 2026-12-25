import { defineStore } from "pinia";
import { computed, ref, shallowReactive } from "vue";
import type { Environment } from "@/ipc/bindings/Environment";
import type { Host } from "@/ipc/bindings/Host";
import { entityDelete, entityList, entitySave, type EditableKind, type EntityMap } from "@/ipc/commands";

const KINDS: readonly EditableKind[] = [
  "group",
  "host",
  "identity",
  "dbConnection",
  "snippet",
  "savedQuery",
  "forward",
  "workspace",
  "credential",
  "observeSource",
  "dashboard",
  "widget",
  "serviceLink",
  "remoteDesktop",
  "terminalConnection",
];
type Lists = { [K in EditableKind]: EntityMap[K][] };

/** Widgets have a title instead of a name. */
const nameOf = (x: { name: string } | { title: string }) => ("name" in x ? x.name : x.title);
const byName = (a: Parameters<typeof nameOf>[0], b: Parameters<typeof nameOf>[0]) =>
  nameOf(a).localeCompare(nameOf(b), undefined, { numeric: true, sensitivity: "base" });

export const useEntities = defineStore("entities", () => {
  const lists = shallowReactive<Lists>({
    group: [],
    host: [],
    identity: [],
    dbConnection: [],
    snippet: [],
    savedQuery: [],
    forward: [],
    workspace: [],
    credential: [],
    observeSource: [],
    dashboard: [],
    widget: [],
    serviceLink: [],
    remoteDesktop: [],
    terminalConnection: [],
  });
  const loaded = ref(false);

  function put<K extends EditableKind>(kind: K, items: EntityMap[K][]) {
    (lists as Record<K, EntityMap[K][]>)[kind] = items.sort(byName);
  }
  const reload = async <K extends EditableKind>(kind: K) => put(kind, await entityList(kind));
  async function loadAll() {
    await Promise.all(KINDS.map((k) => reload(k)));
    loaded.value = true;
  }
  /** Reloads only the editable types among those reported by the core. */
  const reloadKinds = (kinds: string[]) =>
    Promise.all(KINDS.filter((k) => kinds.includes(k)).map((k) => reload(k)));

  async function save<K extends EditableKind>(kind: K, value: EntityMap[K]): Promise<EntityMap[K]> {
    const saved = await entitySave(kind, value);
    put(kind, [...(lists[kind] as EntityMap[K][]).filter((x) => x.id !== saved.id), saved]);
    return saved;
  }
  async function remove(kind: EditableKind, id: string) {
    await entityDelete(kind, id);
    put(kind, (lists[kind] as EntityMap[typeof kind][]).filter((x) => x.id !== id));
  }

  const hostById = computed(() => new Map(lists.host.map((h) => [h.id, h])));
  const dbById = computed(() => new Map(lists.dbConnection.map((d) => [d.id, d])));
  const desktopById = computed(() => new Map(lists.remoteDesktop.map((d) => [d.id, d])));
  const connectionById = computed(() => new Map(lists.terminalConnection.map((c) => [c.id, c])));
  const credentialById = computed(() => new Map(lists.credential.map((c) => [c.id, c])));
  const sourceById = computed(() => new Map(lists.observeSource.map((s) => [s.id, s])));
  const dashboardById = computed(() => new Map(lists.dashboard.map((d) => [d.id, d])));
  const identityById = computed(() => new Map(lists.identity.map((i) => [i.id, i])));
  const dbsByHost = computed(() => {
    const map = new Map<string, EntityMap["dbConnection"][]>();
    for (const d of lists.dbConnection) if (d.hostId) map.set(d.hostId, [...(map.get(d.hostId) ?? []), d]);
    return map;
  });
  const allTags = computed(() =>
    [...new Set([...lists.host, ...lists.dbConnection, ...lists.snippet].flatMap((x) => x.tags))].sort((a, b) =>
      a.localeCompare(b),
    ),
  );
  const userOf = (host: Host) =>
    (host.identityId ? identityById.value.get(host.identityId)?.username : undefined) || host.username;
  const hostEnv = (id: string | null): Environment => (id && hostById.value.get(id)?.environment) || "none";
  /** A database behind a production host is production too. */
  function dbEnv(id: string): Environment {
    const db = dbById.value.get(id);
    if (!db) return "none";
    return hostEnv(db.hostId) === "production" ? "production" : db.environment;
  }

  return {
    lists,
    loaded,
    loadAll,
    reloadKinds,
    save,
    remove,
    hostById,
    dbById,
    desktopById,
    connectionById,
    credentialById,
    sourceById,
    dashboardById,
    identityById,
    dbsByHost,
    allTags,
    userOf,
    hostEnv,
    dbEnv,
  };
});
