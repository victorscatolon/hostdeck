/** CPU, memory and disk on the cards of the deck. */
import { onScopeDispose, shallowRef, watch } from "vue";
import type { HostSummary } from "@/ipc/bindings/HostSummary";
import { observeHostSummary } from "@/ipc/commands";
import { useDocumentVisible } from "./refresh";

export const SUMMARY_INTERVAL = 30_000;
/** From here on the number deserves attention. */
export const FULL = 90;

/** The measures that came, already within 0 and 100. */
export const measures = (s: HostSummary | null) =>
  (["cpu", "memory", "disk"] as const).flatMap((key) => {
    const value = s?.[key];
    return typeof value === "number" && Number.isFinite(value) ? [{ key, value: Math.min(100, Math.max(0, Math.round(value))) }] : [];
  });

/**
 * `connected` false forgets the values; `shown` false only stops asking. A failure hides the summary: the deck is not the place
 * to explain it.
 */
export function useHostSummary(hostId: () => string, connected: () => boolean, shown: () => boolean) {
  const visible = useDocumentVisible();
  const summary = shallowRef<HostSummary | null>(null);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let last = 0;
  let turn = 0;

  async function refresh() {
    const mine = ++turn;
    last = Date.now();
    const found = await observeHostSummary(hostId()).catch(() => null);
    if (mine !== turn) return;
    summary.value = found;
    timer = setTimeout(() => void refresh(), SUMMARY_INTERVAL);
  }
  const stop = () => {
    turn++;
    clearTimeout(timer);
  };
  watch(
    () => [hostId(), connected(), connected() && shown() && visible.value] as const,
    ([id, on, active], old) => {
      stop();
      if (!on || (old && old[0] !== id)) {
        summary.value = null;
        last = 0;
      }
      if (active) timer = setTimeout(() => void refresh(), Math.max(0, last + SUMMARY_INTERVAL - Date.now()));
    },
    { immediate: true },
  );
  onScopeDispose(stop);
  return summary;
}
