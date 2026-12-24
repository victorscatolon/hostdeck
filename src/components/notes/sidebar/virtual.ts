import { computed, onBeforeUnmount, onMounted, ref, type Ref } from "vue";

/** Draws only the rows on the screen, all with the same height. */
export function useVirtualRows(box: Ref<HTMLElement | null>, count: () => number, height: number) {
  const top = ref(0);
  const view = ref(600);
  const EXTRA = 10;
  const start = computed(() => Math.max(0, Math.min(Math.floor(top.value / height), count() - 1) - EXTRA));
  const end = computed(() => Math.min(count(), Math.ceil((top.value + view.value) / height) + EXTRA));
  let observer: ResizeObserver | undefined;
  onMounted(() => {
    if (!box.value || typeof ResizeObserver === "undefined") return;
    observer = new ResizeObserver(([entry]) => {
      // Hidden behind another tab: keep the last size.
      if (entry.contentRect.height) view.value = entry.contentRect.height;
    });
    observer.observe(box.value);
  });
  onBeforeUnmount(() => observer?.disconnect());
  const onScroll = () => (top.value = box.value?.scrollTop ?? 0);
  function show(index: number, center = false) {
    const el = box.value;
    if (!el || index < 0) return;
    const at = index * height;
    if (at >= el.scrollTop && at + height <= el.scrollTop + el.clientHeight) return;
    if (center) el.scrollTop = at - el.clientHeight / 2;
    else el.scrollTop = at < el.scrollTop ? at : at + height - el.clientHeight;
    onScroll();
  }
  return { start, end, total: computed(() => count() * height), onScroll, show };
}
