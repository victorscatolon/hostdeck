<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import type { NoteGraph } from "@/ipc/bindings/NoteGraph";
import type { NoteGraphKind } from "@/ipc/bindings/NoteGraphKind";
import type { NoteGraphNode } from "@/ipc/bindings/NoteGraphNode";
import { fit, toBoard, zoomAt, type Viewport } from "@/lib/notes/canvas/geometry";
import type { FromWorker, ToWorker } from "@/lib/notes/graph/layout";
import { GraphModel, labelAlpha } from "@/lib/notes/graph/model";
import { usePrefs } from "@/stores/prefs";
import CanvasZoom from "../canvas/CanvasZoom.vue";

const props = defineProps<{ graph: NoteGraph; /** Note of the local graph. */ current: string | null; visible: boolean; label: string }>();
const emit = defineEmits<{ open: [node: NoteGraphNode, e: MouseEvent] }>();
const prefs = usePrefs();
const root = ref<HTMLElement | null>(null);
const canvas = ref<HTMLCanvasElement | null>(null);
const zoom = ref(1);
const pointing = ref(false);
let ctx: CanvasRenderingContext2D | null = null;
let size = { w: 0, h: 0 };
let view: Viewport = { x: 0, y: 0, zoom: 1 };
/** Until the user moves the view, it follows the layout. */
let following = true;
let model: GraphModel | null = null;
let hovered = -1;
let dragged = -1;
let frame = 0;
let run = 0;
const worker = new Worker(new URL("../../../lib/notes/graph/worker.ts", import.meta.url), { type: "module" });
const send = (message: ToWorker) => worker.postMessage(message);
const still = matchMedia("(prefers-reduced-motion: reduce)");

let palette = { note: "", file: "", tag: "", unresolved: "", accent: "", text: "", line: "", bg: "", font: "" };
function readPalette() {
  const css = getComputedStyle(document.documentElement);
  const v = (name: string) => css.getPropertyValue(name).trim();
  palette = { note: v("--muted"), file: v("--tag-olive"), tag: v("--tag-blue"), unresolved: v("--faint"), accent: v("--accent"), text: v("--text"), line: v("--edge"), bg: v("--bg"), font: getComputedStyle(document.body).fontFamily };
}

function setView(next: Viewport) {
  view = next;
  zoom.value = next.zoom;
  invalidate();
}
function zoomFit() {
  following = true;
  const box = model?.bounds();
  if (box && size.w) setView(fit(box, size.w, size.h, 1.5, 48));
}
const zoomBy = (factor: number, x = size.w / 2, y = size.h / 2) => {
  following = false;
  setView(zoomAt(view, x, y, view.zoom * factor));
};
const zoomReset = () => zoomBy(1 / view.zoom);

function invalidate() {
  if (props.visible) frame ||= requestAnimationFrame(draw);
}
/** Shapes besides the colours, so as not to depend on them alone. */
function shape(c: CanvasRenderingContext2D, kind: NoteGraphKind, x: number, y: number, r: number) {
  if (kind === "file") c.rect(x - r * 0.85, y - r * 0.85, r * 1.7, r * 1.7);
  else if (kind === "tag") {
    c.moveTo(x, y - r * 1.2);
    c.lineTo(x + r * 1.2, y);
    c.lineTo(x, y + r * 1.2);
    c.lineTo(x - r * 1.2, y);
    c.closePath();
  } else {
    c.moveTo(x + r, y);
    c.arc(x, y, r, 0, Math.PI * 2);
  }
}
function draw() {
  frame = 0;
  const c = ctx;
  const m = model;
  if (!c || !size.w) return;
  const dpr = devicePixelRatio || 1;
  c.setTransform(dpr, 0, 0, dpr, 0, 0);
  c.clearRect(0, 0, size.w, size.h);
  if (!m) return;
  const z = view.zoom;
  c.setTransform(dpr * z, 0, 0, dpr * z, -view.x * z * dpr, -view.y * z * dpr);
  const p = m.positions;
  const focus = dragged >= 0 ? dragged : hovered;
  const near = focus >= 0 ? new Set([focus, ...m.neighbors(focus)]) : null;
  const [x0, y0, x1, y1] = [view.x, view.y, view.x + size.w / z, view.y + size.h / z];

  // One path for all the edges: thousands of strokes would not fit in a frame.
  const lines = (test: ((a: number, b: number) => boolean) | null, color: string, alpha: number, width: number) => {
    c.beginPath();
    for (let e = 0; e < m.edges.length; e += 2) {
      const [a, b] = [m.edges[e], m.edges[e + 1]];
      if (test && !test(a, b)) continue;
      const [ax, ay, bx, by] = [p[a * 2], p[a * 2 + 1], p[b * 2], p[b * 2 + 1]];
      if ((ax < x0 && bx < x0) || (ax > x1 && bx > x1) || (ay < y0 && by < y0) || (ay > y1 && by > y1)) continue;
      c.moveTo(ax, ay);
      c.lineTo(bx, by);
    }
    c.globalAlpha = alpha;
    c.strokeStyle = color;
    c.lineWidth = width / z;
    c.stroke();
  };
  lines(null, palette.line, near ? 0.12 : 0.4, 1);
  if (near) lines((a, b) => a === focus || b === focus, palette.accent, 0.9, 1.5);

  const inside = (i: number) => p[i * 2] > x0 - 30 && p[i * 2] < x1 + 30 && p[i * 2 + 1] > y0 - 30 && p[i * 2 + 1] < y1 + 30;
  const isCurrent = (i: number) => m.nodes[i].kind === "note" && m.nodes[i].id === props.current;
  const batch = (kind: NoteGraphKind, wanted: (i: number) => boolean, color: string, alpha: number) => {
    c.beginPath();
    for (let i = 0; i < m.nodes.length; i++) if (m.nodes[i].kind === kind && inside(i) && wanted(i)) shape(c, kind, p[i * 2], p[i * 2 + 1], m.radii[i]);
    c.globalAlpha = alpha;
    if (kind === "unresolved") {
      c.fillStyle = palette.bg;
      c.fill();
      c.strokeStyle = color;
      c.lineWidth = 1.5 / z;
      c.stroke();
    } else {
      c.fillStyle = color;
      c.fill();
    }
  };
  for (const kind of ["unresolved", "tag", "file", "note"] as const) {
    if (near) {
      batch(kind, (i) => !near.has(i) && !isCurrent(i), palette[kind], 0.2);
      batch(kind, (i) => near.has(i) && i !== focus && !isCurrent(i), palette[kind], 1);
    } else batch(kind, (i) => !isCurrent(i), palette[kind], 1);
  }
  if (props.current) batch("note", isCurrent, palette.accent, 1);
  if (focus >= 0) {
    c.globalAlpha = 1;
    c.beginPath();
    shape(c, m.nodes[focus].kind, p[focus * 2], p[focus * 2 + 1], m.radii[focus]);
    c.fillStyle = palette.accent;
    c.fill();
  }

  c.setTransform(dpr, 0, 0, dpr, 0, 0);
  c.textAlign = "center";
  c.textBaseline = "top";
  c.font = `12px ${palette.font}`;
  c.lineJoin = "round";
  c.lineWidth = 3;
  c.strokeStyle = palette.bg;
  c.fillStyle = palette.text;
  for (let i = 0; i < m.nodes.length; i++) {
    if (!inside(i)) continue;
    const alpha = near ? (near.has(i) ? 1 : 0) : isCurrent(i) ? 1 : labelAlpha(z, m.radii[i]);
    if (alpha <= 0.02) continue;
    const { label } = m.nodes[i];
    const text = label.length > 40 ? `${label.slice(0, 39)}…` : label;
    const [x, y] = [(p[i * 2] - view.x) * z, (p[i * 2 + 1] + m.radii[i] - view.y) * z + 4];
    c.globalAlpha = alpha;
    c.strokeText(text, x, y);
    c.fillText(text, x, y);
  }
  c.globalAlpha = 1;
}

worker.onmessage = ({ data }: MessageEvent<FromWorker>) => {
  if (data.run !== run || !model) return;
  // The node being dragged is already where the pointer is.
  if (dragged >= 0) data.positions.set(model.positions.subarray(dragged * 2, dragged * 2 + 2), dragged * 2);
  model.positions = data.positions;
  if (following) zoomFit();
  invalidate();
};
function load() {
  const next = new GraphModel(props.graph, model ?? undefined);
  if (next.sameShape(model)) {
    model = next;
    return invalidate();
  }
  if (!model) following = true;
  model = next;
  hovered = dragged = -1;
  run++;
  // Until the first answer the new nodes have no place and are not drawn.
  send({ type: "start", run, animate: !still.matches, edges: model.edges, radii: model.radii, positions: model.positions });
  invalidate();
}
watch(() => props.graph, load);
watch(() => props.current, invalidate);
watch(() => props.visible, invalidate);
watch(() => prefs.dark, async () => {
  await nextTick();
  readPalette();
  invalidate();
});

const local = (e: MouseEvent) => {
  const r = canvas.value!.getBoundingClientRect();
  return { x: e.clientX - r.left, y: e.clientY - r.top };
};
const hit = (e: MouseEvent) => {
  const s = local(e);
  const p = toBoard(view, s.x, s.y);
  return model?.hit(p.x, p.y, 4 / view.zoom) ?? -1;
};
function onMove(e: PointerEvent) {
  if (e.buttons) return;
  const at = hit(e);
  if (at === hovered) return;
  hovered = at;
  pointing.value = at >= 0;
  invalidate();
}
function onLeave() {
  if (dragged < 0 && hovered >= 0) {
    hovered = -1;
    invalidate();
  }
}
function onDown(e: PointerEvent) {
  if (e.button > 1) return;
  if (e.button === 1) e.preventDefault();
  const el = canvas.value!;
  const node = e.button === 0 ? hit(e) : -1;
  const start = view;
  let moved = false;
  el.setPointerCapture(e.pointerId);
  const move = (m: PointerEvent) => {
    if (!moved && Math.hypot(m.clientX - e.clientX, m.clientY - e.clientY) < 4) return;
    moved = true;
    following = false;
    if (node < 0) return setView({ ...start, x: start.x - (m.clientX - e.clientX) / start.zoom, y: start.y - (m.clientY - e.clientY) / start.zoom });
    dragged = node;
    const s = local(m);
    const p = toBoard(view, s.x, s.y);
    if (!model || node * 2 >= model.positions.length) return;
    model.positions[node * 2] = p.x;
    model.positions[node * 2 + 1] = p.y;
    send({ type: "drag", node, x: p.x, y: p.y });
    invalidate();
  };
  const up = (u: PointerEvent) => {
    stop();
    if (!moved && node >= 0 && model) emit("open", model.nodes[node], u);
  };
  const stop = () => {
    el.removeEventListener("pointermove", move);
    el.removeEventListener("pointerup", up);
    el.removeEventListener("pointercancel", stop);
    if (dragged >= 0) send({ type: "drop", node: dragged });
    dragged = -1;
    invalidate();
  };
  el.addEventListener("pointermove", move);
  el.addEventListener("pointerup", up);
  el.addEventListener("pointercancel", stop);
}
function onWheel(e: WheelEvent) {
  e.preventDefault();
  const s = local(e);
  const dy = e.deltaY * (e.deltaMode === 1 ? 20 : e.deltaMode === 2 ? size.h : 1);
  zoomBy(Math.exp(-Math.max(-120, Math.min(120, dy)) * (e.ctrlKey ? 0.01 : 0.002)), s.x, s.y);
}
const ARROWS: Record<string, readonly [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
function onKey(e: KeyboardEvent) {
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  const arrow = ARROWS[e.key];
  if (arrow) {
    following = false;
    setView({ ...view, x: view.x + (arrow[0] * 60) / view.zoom, y: view.y + (arrow[1] * 60) / view.zoom });
  } else if (e.key === "+" || e.key === "=") zoomBy(1.25);
  else if (e.key === "-") zoomBy(1 / 1.25);
  else if (e.key === "0" || (e.shiftKey && e.code === "Digit1")) zoomFit();
  else return;
  e.preventDefault();
}
let observer: ResizeObserver | undefined;
onMounted(() => {
  const el = canvas.value!;
  ctx = el.getContext("2d");
  readPalette();
  observer = new ResizeObserver(() => {
    const [w, h] = [root.value?.clientWidth ?? 0, root.value?.clientHeight ?? 0];
    if (!w || !h) return;
    // Keeps what was in the middle.
    if (size.w) view = { ...view, x: view.x + (size.w - w) / 2 / view.zoom, y: view.y + (size.h - h) / 2 / view.zoom };
    size = { w, h };
    const dpr = devicePixelRatio || 1;
    el.width = Math.round(w * dpr);
    el.height = Math.round(h * dpr);
    if (following) zoomFit();
    // Resizing clears the canvas; waiting for the next frame would flicker.
    draw();
  });
  observer.observe(root.value!);
  el.addEventListener("wheel", onWheel, { passive: false });
  load();
});
onBeforeUnmount(() => {
  observer?.disconnect();
  cancelAnimationFrame(frame);
  worker.terminate();
});
defineExpose({ focus: () => canvas.value?.focus() });
</script>
<template>
  <div ref="root" class="relative size-full overflow-hidden">
    <canvas ref="canvas" role="img" tabindex="0" class="absolute inset-0 size-full touch-none outline-offset-[-2px]" :class="pointing && 'cursor-pointer'" :aria-label="label" @pointermove="onMove" @pointerleave="onLeave" @pointerdown="onDown" @keydown="onKey" />
    <div class="absolute bottom-2 right-2"><CanvasZoom :zoom="() => zoom" @by="zoomBy($event)" @reset="zoomReset" @fit="zoomFit" /></div>
  </div>
</template>
