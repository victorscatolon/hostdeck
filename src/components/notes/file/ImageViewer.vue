<script setup lang="ts">
import { ImageOff } from "@lucide/vue";
import { computed, onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import { formatBytes } from "@/lib/format";
import { fit, zoomAt, type Viewport } from "@/lib/notes/canvas/geometry";
import CanvasZoom from "../canvas/CanvasZoom.vue";

/** An image that can be zoomed and dragged. */
defineProps<{ url: string; name: string; size: number }>();
const root = ref<HTMLElement | null>(null);
const natural = ref<{ width: number; height: number } | null>(null);
const broken = ref(false);
const view = shallowRef<Viewport>({ x: 0, y: 0, zoom: 1 });
/** Until the user zooms, it follows the size of the pane. */
let fitted = true;
const box = () => ({ w: root.value?.clientWidth ?? 0, h: root.value?.clientHeight ?? 0 });
function zoomFit() {
  fitted = true;
  const { w, h } = box();
  if (natural.value && w) view.value = fit({ x: 0, y: 0, ...natural.value }, w, h, 1, 16);
}
function zoomBy(factor: number, x = box().w / 2, y = box().h / 2) {
  fitted = false;
  view.value = zoomAt(view.value, x, y, view.value.zoom * factor);
}
function onLoad(e: Event) {
  const img = e.target as HTMLImageElement;
  // An SVG without a size has none; the box of the element is what is drawn.
  natural.value = { width: img.naturalWidth || 300, height: img.naturalHeight || 150 };
  zoomFit();
}
function onWheel(e: WheelEvent) {
  e.preventDefault();
  const r = root.value!.getBoundingClientRect();
  zoomBy(Math.exp(-Math.max(-120, Math.min(120, e.deltaY * (e.deltaMode ? 20 : 1))) * 0.003), e.clientX - r.left, e.clientY - r.top);
}
function onDown(e: PointerEvent) {
  if (e.button > 1 || (e.target as Element).closest("[role=toolbar]")) return;
  const el = root.value!;
  const start = view.value;
  el.setPointerCapture(e.pointerId);
  const move = (m: PointerEvent) => {
    fitted = false;
    view.value = { ...start, x: start.x - (m.clientX - e.clientX) / start.zoom, y: start.y - (m.clientY - e.clientY) / start.zoom };
  };
  el.addEventListener("pointermove", move);
  el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
}
const ARROWS: Record<string, readonly [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
function onKey(e: KeyboardEvent) {
  if (e.ctrlKey || e.metaKey || e.altKey || e.target !== root.value) return;
  const arrow = ARROWS[e.key];
  if (arrow) {
    fitted = false;
    view.value = { ...view.value, x: view.value.x + (arrow[0] * 60) / view.value.zoom, y: view.value.y + (arrow[1] * 60) / view.value.zoom };
  } else if (e.key === "+" || e.key === "=") zoomBy(1.25);
  else if (e.key === "-") zoomBy(1 / 1.25);
  else if (e.key === "0" || (e.shiftKey && e.code === "Digit1")) zoomFit();
  else return;
  e.preventDefault();
}
const style = computed(() => ({
  width: natural.value ? `${natural.value.width}px` : undefined,
  height: natural.value ? `${natural.value.height}px` : undefined,
  transform: `scale(${view.value.zoom}) translate(${-view.value.x}px, ${-view.value.y}px)`,
  visibility: natural.value ? ("visible" as const) : ("hidden" as const),
  imageRendering: view.value.zoom > 2 ? ("pixelated" as const) : undefined,
}));
let observer: ResizeObserver | undefined;
onMounted(() => {
  observer = new ResizeObserver(() => fitted && zoomFit());
  observer.observe(root.value!);
  root.value!.addEventListener("wheel", onWheel, { passive: false });
});
onBeforeUnmount(() => observer?.disconnect());
</script>
<template>
  <UiEmpty v-if="broken" :icon="ImageOff" :title="name" :body="$t('notes.canvas.file.cannotPlay')" />
  <div v-else ref="root" class="relative min-h-0 flex-1 touch-none overflow-hidden outline-offset-[-2px]" role="group" tabindex="0" :aria-label="$t('notes.canvas.file.image', { name })" @pointerdown="onDown" @keydown="onKey">
    <img :src="url" :alt="name" draggable="false" class="absolute left-0 top-0 max-w-none origin-top-left" :style="style" @load="onLoad" @error="broken = true" />
    <div class="absolute bottom-2 right-2"><CanvasZoom :zoom="() => view.zoom" @by="zoomBy($event)" @reset="zoomBy(1 / view.zoom)" @fit="zoomFit" /></div>
    <p v-if="natural" class="absolute bottom-2 left-2 rounded-lg border border-line bg-raised px-2.5 py-1.5 text-xs tabular-nums text-muted">{{ $t("notes.canvas.file.dimensions", { w: natural.width, h: natural.height }) }}, {{ formatBytes(size) }}</p>
  </div>
</template>
