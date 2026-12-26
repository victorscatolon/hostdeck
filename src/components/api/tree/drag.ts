/** Dragging in the tree of requests, with pointer events (ADR 0053). */
import { reactive } from "vue";
import type { ApiItemRef } from "@/ipc/bindings/ApiItemRef";
import type { DropPlace } from "@/lib/api/tree";
import { isTouch } from "@/lib/platform";

export const requestDrag = reactive({ active: false, label: "", x: 0, y: 0, place: null as DropPlace | null });
const EDGE = 26;

export interface TreeDragOptions {
  box: HTMLElement;
  item: ApiItemRef;
  label: string;
  /** `y` is within the content, scrolling included. `null` refuses. */
  placeAt: (y: number) => DropPlace | null;
  /** The pointer stopped over a folder. */
  linger: (folderId: string) => void;
  drop: (place: DropPlace) => void;
}
export function startRequestDrag(e: PointerEvent, o: TreeDragOptions) {
  if (e.button !== 0 || isTouch(e)) return;
  const { clientX: x0, clientY: y0 } = e;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let frame = 0;
  let over: string | null = null;
  const hover = () => {
    const r = o.box.getBoundingClientRect();
    const inside = requestDrag.x >= r.left && requestDrag.x <= r.right && requestDrag.y >= r.top && requestDrag.y <= r.bottom;
    const place = inside ? o.placeAt(requestDrag.y - r.top + o.box.scrollTop) : null;
    requestDrag.place = place;
    const folder = place && !place.before ? place.folderId : null;
    if (folder === over) return;
    over = folder;
    clearTimeout(timer);
    if (folder) timer = setTimeout(() => o.linger(folder), 700);
  };
  const scroll = () => {
    const r = o.box.getBoundingClientRect();
    const by = requestDrag.y < r.top + EDGE ? -7 : requestDrag.y > r.bottom - EDGE ? 7 : 0;
    if (by && requestDrag.x >= r.left && requestDrag.x <= r.right) {
      o.box.scrollTop += by;
      hover();
    }
    frame = requestAnimationFrame(scroll);
  };
  const move = (m: PointerEvent) => {
    Object.assign(requestDrag, { x: m.clientX, y: m.clientY });
    if (!requestDrag.active) {
      if (Math.hypot(m.clientX - x0, m.clientY - y0) < 6) return;
      Object.assign(requestDrag, { active: true, label: o.label });
      frame = requestAnimationFrame(scroll);
    }
    hover();
  };
  const stop = () => {
    clearTimeout(timer);
    cancelAnimationFrame(frame);
    Object.assign(requestDrag, { active: false, place: null });
    removeEventListener("pointermove", move);
    removeEventListener("pointerup", up);
    removeEventListener("pointercancel", stop);
    removeEventListener("keydown", key, { capture: true });
  };
  const up = () => {
    const { active, place } = requestDrag;
    stop();
    if (!active) return;
    // The click that ends the drag must not open what is under the pointer.
    addEventListener("click", swallow, { capture: true, once: true });
    setTimeout(() => removeEventListener("click", swallow, { capture: true }), 0);
    if (place) o.drop(place);
  };
  const key = (k: KeyboardEvent) => {
    if (k.key !== "Escape" || !requestDrag.active) return;
    k.stopPropagation();
    stop();
  };
  addEventListener("pointermove", move);
  addEventListener("pointerup", up);
  addEventListener("pointercancel", stop);
  addEventListener("keydown", key, { capture: true });
}
const swallow = (e: Event) => {
  e.stopPropagation();
  e.preventDefault();
};
