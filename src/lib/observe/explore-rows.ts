/** Long lists where one row has the focus and only what is on the screen is drawn. */
import { computed, nextTick, ref, watch, type Ref } from "vue";
import { i18n } from "@/i18n";
import { useVirtual } from "@/lib/notes/base/virtual";

/** Rows are buttons with `data-row`; the focused one is always drawn, so scrolling does not lose the focus. */
export function useRows(box: Ref<HTMLElement | null>, heights: () => readonly number[]) {
  const { range, offsets, total, reveal } = useVirtual(box, heights);
  const count = computed(() => heights().length);
  const active = ref(0);
  watch(count, (n) => (active.value = Math.min(active.value, Math.max(0, n - 1))));
  const drawn = computed(() => {
    const [first, end] = range.value;
    const rows = Array.from({ length: Math.max(0, end - first) }, (_, i) => first + i);
    if (active.value >= count.value) return rows;
    return active.value < first ? [active.value, ...rows] : active.value >= end ? [...rows, active.value] : rows;
  });
  async function go(to: number) {
    if (!count.value) return;
    active.value = Math.min(count.value - 1, Math.max(0, to));
    reveal(active.value);
    await nextTick();
    box.value?.querySelector<HTMLElement>(`[data-row="${active.value}"]`)?.focus({ preventScroll: true });
  }
  function onKey(e: KeyboardEvent) {
    if (!(e.target as HTMLElement).hasAttribute("data-row") || e.altKey || e.ctrlKey || e.metaKey) return;
    const to = { ArrowDown: active.value + 1, ArrowUp: active.value - 1, PageDown: active.value + 15, PageUp: active.value - 15, Home: 0, End: count.value - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    void go(to);
  }
  return { drawn, offsets, total, active, go, onKey };
}

const DAY = 86_400_000;
const two = (n: number, size = 2) => String(n).padStart(size, "0");
const sameDay = (a: Date, b: Date) => a.toDateString() === b.toDateString();
/** Local time, with the day only when it is not today. */
export function shortMoment(ms: number, millis = false, now = Date.now()): string {
  const d = new Date(ms);
  const time = `${two(d.getHours())}:${two(d.getMinutes())}:${two(d.getSeconds())}${millis ? `.${two(d.getMilliseconds(), 3)}` : ""}`;
  return sameDay(d, new Date(now)) ? time : `${two(d.getMonth() + 1)}-${two(d.getDate())} ${time}`;
}
export const fullMoment = (ms: number) => new Date(ms).toLocaleString(i18n.global.locale.value, { dateStyle: "medium", timeStyle: "long" });
export function timeAgo(ms: number, now = Date.now()): string {
  const format = new Intl.RelativeTimeFormat(i18n.global.locale.value, { numeric: "auto", style: "short" });
  const past = Math.max(0, now - ms);
  if (past < 60_000) return format.format(-Math.round(past / 1000), "second");
  if (past < 3_600_000) return format.format(-Math.round(past / 60_000), "minute");
  return past < DAY ? format.format(-Math.round(past / 3_600_000), "hour") : format.format(-Math.round(past / DAY), "day");
}
