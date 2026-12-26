/** A list that comes in pages, with a filter that is typed. */
import { computed, onScopeDispose, ref, shallowRef, watch, type Ref } from "vue";
import { useRefreshClock } from "../observe/refresh";
import { useLoad } from "./load";

const REFRESH_SECS = 60;
const TYPING_MS = 350;

/** `fields` ask again at once, and `typed` after a pause. */
export function usePages<T>(ask: (cursor: string | null, connect: boolean, opId: string) => Promise<{ items: T[]; next: string | null }>, { fields, typed, visible }: { fields: Ref<unknown>[]; typed: Ref<unknown>[]; visible: () => boolean }) {
  const items = shallowRef<T[] | null>(null);
  const next = ref<string | null>(null);
  /** More than the first page is on screen: the automatic refresh would throw the rest away. */
  const grown = ref(false);
  let cursor: string | null = null;
  const { data, error, at, busy, load } = useLoad(async (connect, opId) => {
    const from = cursor;
    return { from, page: await ask(from, connect, opId) };
  });
  watch(data, (answer) => {
    if (!answer) return;
    items.value = answer.from ? [...(items.value ?? []), ...answer.page.items] : answer.page.items;
    next.value = answer.page.next;
    grown.value = !!answer.from;
  });
  function read(from: string | null, auto = false) {
    cursor = from;
    return load(auto);
  }
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** Another question: what is on screen is not its answer. */
  function restart() {
    clearTimeout(timer);
    items.value = null;
    next.value = null;
    void read(null);
  }
  watch(typed, () => {
    clearTimeout(timer);
    timer = setTimeout(restart, TYPING_MS);
  });
  watch(fields, restart);
  onScopeDispose(() => clearTimeout(timer));
  useRefreshClock(ref(REFRESH_SECS), computed(() => visible() && !grown.value), () => !busy.value && void read(null, true));
  restart();
  return { items, next, error, at, busy, refresh: () => read(null), more: () => read(next.value) };
}
