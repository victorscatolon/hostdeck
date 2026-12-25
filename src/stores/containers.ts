/** Docker and Podman engines that were found, the one on screen and what is being done in them. */
import { defineStore } from "pinia";
import { computed, reactive, ref, shallowRef } from "vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { ContainerEngineInfo } from "@/ipc/bindings/ContainerEngineInfo";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import { containerEngines } from "@/ipc/commands";
import { chooseEngine, sameSource, type EngineChoice } from "@/lib/containers/engine";
import type { ActionType } from "@/lib/containers/list";

/** Looking again costs a few processes, so coming back to the window does not always do it. */
const LOOK_AGAIN = 30_000;

export interface ContainerFailure {
  id: string;
  name: string;
  error: AppError;
}

export const useContainers = defineStore("containers", () => {
  const engines = shallowRef<ContainerEngineInfo[]>([]);
  const loaded = ref(false);
  /** What leads to the page only exists with an engine to show. */
  const available = computed(() => engines.value.length > 0);
  const choice = shallowRef<EngineChoice | null>(null);
  const current = computed(() => chooseEngine(engines.value, choice.value)?.source ?? null);
  const info = computed(() => engines.value.find((e) => current.value && sameSource(e.source, current.value)) ?? null);

  /** What the core says by itself is newer than an answer on its way. */
  let news = 0;
  function set(list: ContainerEngineInfo[]) {
    news++;
    engines.value = list;
    loaded.value = true;
  }
  async function read(refresh: boolean) {
    const before = news;
    const list = await containerEngines(refresh);
    if (before === news) set(list);
  }
  let looking: Promise<void> | null = null;
  let lookedAt = 0;
  /** A failure keeps the engines known so far. */
  function refresh(force = false): Promise<void> {
    if (looking) return looking;
    if (!force && Date.now() - lookedAt < LOOK_AGAIN) return Promise.resolve();
    looking = read(true).finally(() => {
      looking = null;
      lookedAt = Date.now();
    });
    return looking;
  }
  /** First what is saved, which is immediate, and then what is really there. */
  async function start() {
    await read(false).catch(() => undefined);
    await refresh().catch(() => undefined);
  }

  const select = (source: ContainerSource) => (choice.value = { source, fixed: true });
  /** The page is using this one: from here on it only changes when the user asks. */
  const keep = () => (choice.value = chooseEngine(engines.value, choice.value));

  /** Containers with an action on the way. */
  const busy = reactive(new Map<string, ActionType>());
  /** Closed projects, by engine and name. */
  const collapsed = reactive(new Set<string>());

  return { engines, loaded, available, current, info, set, refresh, start, select, keep, busy, collapsed };
});
