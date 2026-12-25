/** Follows the engine on screen: its containers, their use of the machine, and what happens when the connection drops. */
import { computed, onScopeDispose, ref, shallowReactive, shallowRef, watch } from "vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { ContainerEvent } from "@/ipc/bindings/ContainerEvent";
import type { ContainerItem } from "@/ipc/bindings/ContainerItem";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import type { ContainerStats } from "@/ipc/bindings/ContainerStats";
import type { ErrorCode } from "@/ipc/bindings/ErrorCode";
import { containerWatch, opCancel } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { useContainers } from "@/stores/containers";
import { sourceKey } from "./engine";

const RETRIES = 6;
/** A connection that lasted this long was good: the count starts again. */
const STEADY = 15_000;
/** The others need the user, or would fail again in the same way. */
const PASSING = new Set<ErrorCode>(["network", "timeout", "io"]);
export const retryDelay = (attempt: number) => Math.min(30_000, 1000 * 2 ** attempt);

export type WatchPhase = "idle" | "opening" | "live" | "lost";

export function useWatch(source: () => ContainerSource | null, shown: () => boolean, onResources: () => void) {
  const store = useContainers();
  const phase = ref<WatchPhase>("idle");
  const error = shallowRef<AppError | null>(null);
  /** `null` until the first list. */
  const items = shallowRef<ContainerItem[] | null>(null);
  const stats = shallowReactive(new Map<string, ContainerStats>());
  /** The user asked to turn on what was off. */
  const woken = ref(false);
  /** Waiting to try again by itself. */
  const retrying = ref(false);

  const key = computed(() => {
    const now = source();
    return now && sourceKey(now);
  });
  const wanted = computed(() => shown() && !!key.value && (store.info?.state === "ready" || woken.value));

  let turn = 0;
  let opId = "";
  let attempt = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function stop() {
    turn++;
    clearTimeout(timer);
    retrying.value = false;
    if (opId) void opCancel(opId).catch(() => undefined);
    opId = "";
    phase.value = "idle";
  }
  function receive(e: ContainerEvent) {
    if (e.type === "resources") return onResources();
    if (e.type === "list") {
      phase.value = "live";
      error.value = null;
      items.value = e.containers;
      const known = new Set(e.containers.map((c) => c.id));
      for (const id of stats.keys()) if (!known.has(id)) stats.delete(id);
      return;
    }
    const now = new Set(e.stats.map((s) => s.id));
    for (const id of stats.keys()) if (!now.has(id)) stats.delete(id);
    for (const s of e.stats) stats.set(s.id, s);
  }
  function start() {
    const now = source();
    if (!now) return;
    stop();
    const mine = turn;
    const own = (opId = crypto.randomUUID());
    const since = Date.now();
    phase.value = "opening";
    const ended = (e: unknown) => {
      if (mine !== turn) return;
      opId = "";
      stats.clear();
      const lasted = phase.value === "live" && Date.now() - since > STEADY;
      const failure = toAppError(e ?? { code: "network" });
      phase.value = failure.code === "cancelled" ? "idle" : "lost";
      error.value = failure.code === "cancelled" ? null : failure;
      woken.value = false;
      // It may have been turned off, which is not something to insist on.
      void store.refresh(true).catch(() => undefined);
      if (lasted) attempt = 0;
      if (!wanted.value || !PASSING.has(failure.code) || attempt >= RETRIES) return;
      retrying.value = true;
      timer = setTimeout(start, retryDelay(attempt++));
    };
    containerWatch(now, own, (e) => mine === turn && receive(e)).then(() => ended(null), ended);
  }
  /** Asked by the user, also to turn on what is off. */
  function open() {
    attempt = 0;
    error.value = null;
    // A question to the user, such as a new key, must not lead to another engine becoming ready meanwhile.
    const now = source();
    if (now) store.select(now);
    woken.value = store.info?.state !== "ready";
    if (wanted.value && phase.value !== "opening" && phase.value !== "live") start();
  }

  watch(key, () => {
    stop();
    woken.value = false;
    attempt = 0;
    error.value = null;
    items.value = null;
    stats.clear();
  }, { flush: "sync" });
  watch([wanted, key], ([on]) => {
    if (!on) return stop();
    store.keep();
    if (phase.value !== "opening" && phase.value !== "live") start();
  }, { immediate: true });
  // From here on, turning off again is not undone by itself.
  watch(() => store.info?.state, (state) => {
    if (state === "ready") woken.value = false;
  });
  onScopeDispose(stop);

  return { phase, error, items, stats, retrying, open };
}
