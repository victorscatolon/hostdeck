/** Dragging a card with pointer events (ADR 0053). Columns have `data-column` and cards `data-card`. */
import { onScopeDispose, reactive } from "vue";

const EDGE = 44;
const STEP = 10;
export interface CardDrag {
  id: string | null;
  title: string;
  x: number;
  y: number;
  /** `null` when it cannot be dropped here. */
  column: string | null;
  /** The card it would go before; `null` is the end of the column. */
  before: string | null;
}

export function useCardDrag(root: () => HTMLElement | null, accepts: (columnId: string) => boolean, drop: (id: string, columnId: string, beforeId: string | null) => void) {
  const drag = reactive<CardDrag>({ id: null, title: "", x: 0, y: 0, column: null, before: null });
  let release: (() => void) | undefined;

  function hover() {
    const box = root();
    const el = document.elementFromPoint(drag.x, drag.y);
    const column = el && box?.contains(el) ? el.closest<HTMLElement>("[data-column]") : null;
    const id = column?.dataset.column ?? null;
    drag.column = id !== null && accepts(id) ? id : null;
    const others = drag.column === null ? [] : [...column!.querySelectorAll<HTMLElement>("[data-card]")].filter((c) => c.dataset.card !== drag.id);
    const next = others.find((c) => {
      const r = c.getBoundingClientRect();
      return drag.y < r.top + r.height / 2;
    });
    drag.before = next?.dataset.card ?? null;
  }
  /** Near an edge, the board goes sideways and the column under the pointer goes up or down. */
  function scroll() {
    const box = root();
    if (!box) return;
    const near = (at: number, from: number, to: number) => (at < from + EDGE ? -STEP : at > to - EDGE ? STEP : 0);
    const r = box.getBoundingClientRect();
    if (drag.y >= r.top && drag.y <= r.bottom) box.scrollLeft += near(drag.x, r.left, r.right);
    const list = document.elementFromPoint(drag.x, drag.y)?.closest<HTMLElement>("[data-column]")?.querySelector<HTMLElement>("[data-scroll]");
    if (list && box.contains(list)) {
      const l = list.getBoundingClientRect();
      list.scrollTop += near(drag.y, l.top, l.bottom);
    }
    hover();
  }

  function start(e: PointerEvent, id: string, title: string) {
    if (e.button !== 0 || e.pointerType === "touch") return;
    release?.();
    const { clientX, clientY } = e;
    let frame = 0;
    const loop = () => {
      scroll();
      frame = requestAnimationFrame(loop);
    };
    const move = (m: PointerEvent) => {
      drag.x = m.clientX;
      drag.y = m.clientY;
      if (drag.id !== null) return hover();
      if (Math.hypot(m.clientX - clientX, m.clientY - clientY) < 6) return;
      Object.assign(drag, { id, title });
      hover();
      frame = requestAnimationFrame(loop);
    };
    const up = () => {
      const { id: moved, column, before } = drag;
      release?.();
      if (moved === null) return;
      // The click that ends the drag must not open the card.
      addEventListener("click", swallow, { capture: true, once: true });
      setTimeout(() => removeEventListener("click", swallow, { capture: true }), 0);
      if (column !== null) drop(moved, column, before);
    };
    const lost = () => release?.();
    const key = (k: KeyboardEvent) => {
      if (k.key !== "Escape" || drag.id === null) return;
      k.stopPropagation();
      release?.();
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
    addEventListener("pointercancel", lost);
    addEventListener("keydown", key, { capture: true });
    release = () => {
      cancelAnimationFrame(frame);
      removeEventListener("pointermove", move);
      removeEventListener("pointerup", up);
      removeEventListener("pointercancel", lost);
      removeEventListener("keydown", key, { capture: true });
      Object.assign(drag, { id: null, column: null, before: null });
      release = undefined;
    };
  }
  onScopeDispose(() => release?.());
  return { drag, start };
}
const swallow = (e: Event) => {
  e.stopPropagation();
  e.preventDefault();
};
