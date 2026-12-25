/** Images, volumes and networks of the engine on screen, read again when something changes and somebody is looking. */
import { computed, onScopeDispose, ref, shallowRef, watch } from "vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { ContainerResources } from "@/ipc/bindings/ContainerResources";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import { containerResources } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { sourceKey } from "./engine";

/** A `compose up` announces dozens of changes in a row. */
const GATHER = 300;

export function useResources(source: () => ContainerSource | null, wanted: () => boolean) {
  const all = shallowRef<ContainerResources | null>(null);
  const error = shallowRef<AppError | null>(null);
  const stale = ref(true);
  let turn = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  async function load() {
    const now = source();
    if (!now) return;
    clearTimeout(timer);
    const mine = ++turn;
    stale.value = false;
    try {
      const found = await containerResources(now);
      if (mine !== turn) return;
      all.value = found;
      error.value = null;
    } catch (e) {
      if (mine === turn) error.value = toAppError(e);
    }
  }
  /** Something changed: read now, or when it is on screen again. */
  function changed() {
    stale.value = true;
    clearTimeout(timer);
    if (wanted()) timer = setTimeout(load, GATHER);
  }
  const key = computed(() => {
    const now = source();
    return now && sourceKey(now);
  });
  watch(key, () => {
    turn++;
    clearTimeout(timer);
    all.value = null;
    error.value = null;
    stale.value = true;
  }, { flush: "sync" });
  watch([wanted, key], ([on]) => on && stale.value && void load(), { immediate: true });
  onScopeDispose(() => {
    turn++;
    clearTimeout(timer);
  });
  return { all, error, load, changed };
}
