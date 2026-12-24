import { computed, onBeforeUnmount, ref, watch, type Ref } from "vue";

/** First and last item inside a window. `offsets` has one entry more than the items: the total. */
export function windowOf(offsets: readonly number[], top: number, height: number, extra: number): [first: number, end: number] {
  const n = offsets.length - 1;
  const at = (y: number) => {
    let lo = 0;
    let hi = n;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (offsets[mid] <= y) lo = mid;
      else hi = mid - 1;
    }
    return lo;
  };
  return [Math.min(n, at(Math.max(0, top - extra))), Math.min(n, at(top + height + extra) + 1)];
}

/** Draws only the visible items of a list with known heights. */
export function useVirtual(scroller: Ref<HTMLElement | null>, heights: () => readonly number[]) {
  const top = ref(0);
  const height = ref(600);
  const width = ref(0);
  const offsets = computed(() => {
    const out = [0];
    for (const h of heights()) out.push(out[out.length - 1] + h);
    return out;
  });
  const range = computed(() => windowOf(offsets.value, top.value, height.value, 200));
  const onScroll = () => (top.value = scroller.value?.scrollTop ?? 0);
  const observer = new ResizeObserver(() => {
    height.value = scroller.value?.clientHeight ?? 0;
    width.value = scroller.value?.clientWidth ?? 0;
    onScroll();
  });
  watch(scroller, (el, old) => {
    if (old) {
      observer.unobserve(old);
      old.removeEventListener("scroll", onScroll);
    }
    if (el) {
      observer.observe(el);
      el.addEventListener("scroll", onScroll, { passive: true });
    }
  }, { immediate: true });
  onBeforeUnmount(() => {
    observer.disconnect();
    scroller.value?.removeEventListener("scroll", onScroll);
  });
  /** Scrolls the least to show an item; `head` and `foot` are what covers the ends. */
  function reveal(i: number, head = 0, foot = 0) {
    const el = scroller.value;
    if (!el || i < 0 || i >= offsets.value.length - 1) return;
    const [a, b] = [offsets.value[i], offsets.value[i + 1]];
    if (a < el.scrollTop) el.scrollTop = a;
    else if (b + head + foot > el.scrollTop + el.clientHeight) el.scrollTop = b + head + foot - el.clientHeight;
  }
  return { range, offsets, total: computed(() => offsets.value[offsets.value.length - 1]), width, reveal };
}
