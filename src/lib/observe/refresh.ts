/** When the widgets of a dashboard ask again, and one query at a time for each. */
import { onScopeDispose, ref, shallowRef, watch, type Ref } from "vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { QueryRequest } from "@/ipc/bindings/QueryRequest";
import type { QueryResult } from "@/ipc/bindings/QueryResult";
import type { TimeRange } from "@/ipc/bindings/TimeRange";
import { observeQuery, opCancel } from "@/ipc/commands";
import { toAppError } from "../errors";
import { newId } from "../layout";

export const PERIODS = [15, 60, 180, 360, 720, 1440, 2880, 10_080, 43_200] as const;
export const REFRESH_SECS = [0, 10, 30, 60, 300, 900] as const;
export const rangeOf = (minutes: number, now = Date.now()): TimeRange => ({ fromMs: now - Math.max(1, minutes) * 60_000, toMs: now });

export interface Loaded {
  result: QueryResult;
  range: TimeRange;
  at: number;
}
/**
 * `auto`: gives way to what is already running and never opens a connection. `manual`: only takes the place of an automatic
 * one. `replace`: what was asked changed, so whatever is running is no longer wanted.
 */
export type RunMode = "auto" | "manual" | "replace";

export function useWidgetQuery() {
  const loaded = shallowRef<Loaded | null>(null);
  const error = shallowRef<AppError | null>(null);
  const busy = ref(false);
  let current: { opId: string; mode: RunMode } | null = null;

  function cancel() {
    if (!current) return;
    void opCancel(current.opId).catch(() => undefined);
    current = null;
    busy.value = false;
  }
  async function run(request: QueryRequest, mode: RunMode) {
    if (current && (mode === "auto" || (mode === "manual" && current.mode !== "auto"))) return;
    cancel();
    const mine = { opId: newId(), mode };
    current = mine;
    busy.value = true;
    try {
      const result = await observeQuery(request, mode !== "auto", mine.opId);
      if (current !== mine) return;
      loaded.value = { result, range: request.range, at: Date.now() };
      error.value = null;
    } catch (e) {
      // The previous data stays: the widget shows it as old.
      if (current === mine) error.value = toAppError(e);
    } finally {
      if (current === mine) {
        current = null;
        busy.value = false;
      }
    }
  }
  function reset() {
    cancel();
    loaded.value = null;
    error.value = null;
  }
  onScopeDispose(cancel);
  return { loaded, error, busy, run, cancel, reset };
}

/** How long until the next refresh; an overdue one is immediate. */
export const untilNext = (lastAt: number, secs: number, now = Date.now()) => Math.max(0, lastAt + secs * 1000 - now);

/** Calls `fire` every `secs` while `active`. Coming back after more than one interval refreshes at once. */
export function useRefreshClock(secs: Ref<number>, active: Ref<boolean>, fire: () => void) {
  let last = Date.now();
  let timer: ReturnType<typeof setTimeout> | undefined;
  function plan() {
    clearTimeout(timer);
    if (!active.value || secs.value <= 0) return;
    timer = setTimeout(() => {
      last = Date.now();
      fire();
      plan();
    }, untilNext(last, secs.value));
  }
  /** Something else has just refreshed everything. */
  function restart() {
    last = Date.now();
    plan();
  }
  watch([secs, active], plan, { immediate: true });
  onScopeDispose(() => clearTimeout(timer));
  return { restart };
}

/** False while the window is minimised or covered by another tab. */
export function useDocumentVisible() {
  const visible = ref(!document.hidden);
  const update = () => (visible.value = !document.hidden);
  document.addEventListener("visibilitychange", update);
  onScopeDispose(() => document.removeEventListener("visibilitychange", update));
  return visible;
}
