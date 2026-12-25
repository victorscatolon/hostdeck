import { defineStore } from "pinia";
import { computed, ref, shallowRef } from "vue";
import type { ApiChanged } from "@/ipc/bindings/ApiChanged";
import type { ApiCollection } from "@/ipc/bindings/ApiCollection";
import type { ApiEnvironment } from "@/ipc/bindings/ApiEnvironment";
import type { ApiLocal } from "@/ipc/bindings/ApiLocal";
import type { ApiRequestMeta } from "@/ipc/bindings/ApiRequestMeta";
import type { ApiTree } from "@/ipc/bindings/ApiTree";
import type { ApiValue } from "@/ipc/bindings/ApiValue";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import type { Environment } from "@/ipc/bindings/Environment";
import type { Host } from "@/ipc/bindings/Host";
import * as ipc from "@/ipc/commands";
import type { AppEvents } from "@/ipc/commands";
import { onNotesLock } from "@/lib/notes/lock";
import { useEntities } from "./entities";

/** The id of the globals, as in the core. */
export const GLOBALS = "globals";
const byName = (a: { name: string }, b: { name: string }) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" });
const NO_VARIABLES: ApiVisibleVariable[] = [];
/** What is used of `ApiLocal`: the drafts come with each request. */
type Local = Pick<ApiLocal, "environmentId" | "values" | "trustedCerts">;

/** Collections, environments and what is chosen on this computer. The trees are only read when something shows them. */
export const useApi = defineStore("api", () => {
  const entities = useEntities();
  const collections = shallowRef<ApiCollection[]>([]);
  const environments = shallowRef<ApiEnvironment[]>([]);
  const trees = shallowRef<ReadonlyMap<string, ApiTree>>(new Map());
  const locals = shallowRef<ReadonlyMap<string, Local>>(new Map());
  const loaded = ref(false);
  /** Increases with every `api:changed`: watch it to refresh what was read from the core. */
  const changes = ref(0);
  /** What the user types in the browser to get a token. The pane that asked for it clears it. */
  const deviceCode = shallowRef<AppEvents["api:device-code"] | null>(null);
  /** Host chosen in a pane instead of the collection's, until the app closes. Empty is this computer. */
  const hosts = shallowRef<ReadonlyMap<string, string>>(new Map());

  const collectionById = computed(() => new Map(collections.value.map((c) => [c.id, c])));
  const environmentById = computed(() => new Map(environments.value.map((e) => [e.id, e])));
  const globals = computed(() => environmentById.value.get(GLOBALS));

  /** Changes on locking: what was asked before does not come back into the memory. */
  let session = 0;

  // Trees
  const treeOf = (collectionId: string): ApiTree | undefined => trees.value.get(collectionId);
  const requestMeta = (collectionId: string, id: string): ApiRequestMeta | undefined => treeOf(collectionId)?.requests.find((r) => r.id === id);
  /** Only the answer to the last question counts, as an older one may arrive later. */
  const asked = new Map<string, number>();
  let question = 0;
  async function loadTree(collectionId: string): Promise<ApiTree | undefined> {
    const mine = session;
    const order = ++question;
    asked.set(collectionId, order);
    const tree = await ipc.apiTree(collectionId);
    if (mine !== session) return undefined;
    if (asked.get(collectionId) === order) trees.value = new Map(trees.value).set(collectionId, tree);
    return treeOf(collectionId);
  }
  const ensureTree = async (collectionId: string) => treeOf(collectionId) ?? (await loadTree(collectionId));

  // Loading
  async function loadLocal(collectionId: string) {
    const mine = session;
    const { environmentId, values, trustedCerts } = await ipc.apiLocalGet(collectionId);
    if (mine === session) locals.value = new Map(locals.value).set(collectionId, { environmentId, values, trustedCerts });
  }
  async function loadEnvironments() {
    const mine = session;
    const list = await ipc.apiEnvironments(null);
    if (mine === session) environments.value = list.sort((a, b) => a.sort - b.sort || byName(a, b));
  }
  async function loadCollections() {
    const mine = session;
    const list = await ipc.apiCollections();
    if (mine !== session) return;
    collections.value = list.sort(byName);
    const known = new Set(list.map((c) => c.id));
    trees.value = new Map([...trees.value].filter(([id]) => known.has(id)));
    locals.value = new Map([...locals.value].filter(([id]) => known.has(id)));
  }
  async function load() {
    const mine = session;
    await Promise.all([loadCollections(), loadEnvironments()]);
    // A linked folder that is missing does not keep the others from loading.
    await Promise.allSettled(collections.value.map((c) => loadLocal(c.id)));
    if (mine === session) loaded.value = true;
  }
  /** Handler of `api:changed`. */
  async function changed(e: ApiChanged) {
    const mine = session;
    const everything = !e.collections.length && !e.environments;
    const ids = everything ? [...collectionById.value.keys()] : e.collections;
    const open = ids.filter((id) => trees.value.has(id));
    try {
      if (everything) await load();
      else {
        await Promise.all([...(ids.length ? [loadCollections()] : []), ...(e.environments ? [loadEnvironments()] : [])]);
        const affected = e.environments ? collections.value.map((c) => c.id) : ids;
        await Promise.allSettled(affected.filter((id) => collectionById.value.has(id)).map(loadLocal));
      }
      await Promise.all(open.filter((id) => collectionById.value.has(id)).map(loadTree));
    } finally {
      if (mine === session) changes.value++;
    }
  }
  /** On locking: names, addresses and values are as private as the rest. */
  function clear() {
    session++;
    collections.value = [];
    environments.value = [];
    trees.value = new Map();
    locals.value = new Map();
    hosts.value = new Map();
    visible.value = new Map();
    waiting.clear();
    loaded.value = false;
  }
  onNotesLock(clear);

  // Environments
  /** Those that can be chosen in a collection; the globals are always in effect. */
  const environmentsOf = (collectionId: string) => environments.value.filter((e) => !e.global && (e.collectionId === null || e.collectionId === collectionId));
  function activeEnvironment(collectionId: string): ApiEnvironment | undefined {
    const id = locals.value.get(collectionId)?.environmentId;
    return id ? environmentsOf(collectionId).find((e) => e.id === id) : undefined;
  }
  const localOf = (collectionId: string): Local => locals.value.get(collectionId) ?? { environmentId: null, values: {}, trustedCerts: {} };
  async function selectEnvironment(collectionId: string, environmentId: string | null) {
    const before = localOf(collectionId);
    locals.value = new Map(locals.value).set(collectionId, { ...before, environmentId });
    try {
      await ipc.apiEnvironmentSelect(collectionId, environmentId);
      changes.value++;
    } catch (e) {
      locals.value = new Map(locals.value).set(collectionId, before);
      throw e;
    }
  }
  /** Value of this computer, which hides the shared one. `null` goes back to it. */
  async function setLocalValue(collectionId: string, scope: string, key: string, value: ApiValue | null, secret: boolean) {
    await ipc.apiLocalValueSet(collectionId, scope, key, value, secret);
    await loadLocal(collectionId);
    changes.value++;
  }

  // Variables
  const visible = shallowRef<ReadonlyMap<string, { at: number; list: ApiVisibleVariable[] }>>(new Map());
  const waiting = new Set<string>();
  /** Those a request in the folder sees. Read on the first use and after each change; until then, the last known. */
  function variablesFor(collectionId: string, folderId: string | null): ApiVisibleVariable[] {
    const environmentId = activeEnvironment(collectionId)?.id ?? null;
    const key = JSON.stringify([collectionId, folderId, environmentId]);
    const known = visible.value.get(key);
    const at = changes.value;
    const pending = `${key}${at}`;
    if (known?.at !== at && !waiting.has(pending) && collectionById.value.has(collectionId)) {
      waiting.add(pending);
      const mine = session;
      // Without the variables only the completion and the hover are missing: sending resolves them in the core.
      void ipc
        .apiVariables(collectionId, folderId, environmentId)
        .catch(() => known?.list ?? NO_VARIABLES)
        .then((list) => {
          if (mine !== session) return;
          waiting.delete(pending);
          if ((visible.value.get(key)?.at ?? -1) < at) visible.value = new Map(visible.value).set(key, { at, list });
        });
    }
    return known?.list ?? NO_VARIABLES;
  }

  // Host and production
  /** For `ApiCall.hostId`: `null` is the host of the collection. */
  const callHost = (collectionId: string): string | null => hosts.value.get(collectionId) ?? null;
  const hostOf = (collectionId: string): Host | undefined => entities.hostById.get((callHost(collectionId) ?? collectionById.value.get(collectionId)?.hostId) || "");
  function selectHost(collectionId: string, hostId: string | null) {
    const next = new Map(hosts.value);
    if (hostId === null || hostId === (collectionById.value.get(collectionId)?.hostId ?? "")) next.delete(collectionId);
    else next.set(collectionId, hostId);
    hosts.value = next;
  }
  /** Production if the collection, its active environment or the host it goes through is. */
  function envOf(collectionId: string): Environment {
    const collection = collectionById.value.get(collectionId);
    if (!collection) return "none";
    const active = activeEnvironment(collectionId)?.environment ?? "none";
    if ([collection.environment, active, hostOf(collectionId)?.environment].includes("production")) return "production";
    return active === "none" ? collection.environment : active;
  }

  // Actions
  const put = <T extends { id: string }>(list: T[], item: T) => (list.some((x) => x.id === item.id) ? list.map((x) => (x.id === item.id ? item : x)) : [...list, item]);
  function keep(saved: ApiCollection) {
    collections.value = put(collections.value, saved).sort(byName);
    return saved;
  }
  const saveCollection = async (value: ApiCollection) => keep(await ipc.apiCollectionSave(value));
  async function removeCollection(id: string) {
    await ipc.apiCollectionDelete(id);
    collections.value = collections.value.filter((c) => c.id !== id);
    environments.value = environments.value.filter((e) => e.collectionId !== id);
  }
  const duplicateCollection = async (id: string) => keep(await ipc.apiCollectionDuplicate(id));
  async function saveEnvironment(value: ApiEnvironment) {
    const saved = await ipc.apiEnvironmentSave(value);
    environments.value = put(environments.value, saved).sort((a, b) => a.sort - b.sort || byName(a, b));
    changes.value++;
    return saved;
  }
  async function removeEnvironment(id: string) {
    await ipc.apiEnvironmentDelete(id);
    environments.value = environments.value.filter((e) => e.id !== id);
    changes.value++;
  }

  return {
    collections, collectionById, environments, environmentById, globals, trees, locals, loaded, changes, deviceCode,
    load, loadTree, ensureTree, treeOf, requestMeta, loadLocal, localOf, changed,
    environmentsOf, activeEnvironment, selectEnvironment, setLocalValue, variablesFor,
    callHost, hostOf, selectHost, envOf,
    keep, saveCollection, removeCollection, duplicateCollection, saveEnvironment, removeEnvironment,
  };
});
