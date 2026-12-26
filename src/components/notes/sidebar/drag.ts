/** Moving items of the tree with pointer events (ADR 0053), inside it or to a canvas or an editor. */
import { reactive } from "vue";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import { canMove, moveItems } from "@/lib/notes/actions";
import { canDropNoteItems, dropNoteItems } from "@/lib/notes/drop";
import { isTouch } from "@/lib/platform";

export const treeDrag = reactive({
  active: false,
  label: "",
  x: 0,
  y: 0,
  /** Folder id under the pointer, `""` for the root, `null` when it cannot be dropped in the tree. */
  over: null as string | null,
  /** Over something outside the tree that accepts it. */
  outside: false,
});

const EDGE = 28;
/** `items` is only asked for when the drag begins. `linger` opens the folder the pointer stops over. */
export function startTreeDrag(e: PointerEvent, box: HTMLElement, items: () => { refs: NoteItemRef[]; label: string }, linger: (folderId: string) => void) {
  if (e.button !== 0 || isTouch(e)) return;
  const { clientX: x0, clientY: y0 } = e;
  let refs: NoteItemRef[] = [];
  let timer: ReturnType<typeof setTimeout> | undefined;
  let frame = 0;

  const hover = () => {
    const el = document.elementFromPoint(treeDrag.x, treeDrag.y);
    const inside = !!el && box.contains(el);
    const folder = inside ? (el.closest<HTMLElement>("[data-folder]")?.dataset.folder ?? "") : null;
    const over = folder !== null && canMove(refs, folder || null) ? folder : null;
    if (over !== treeDrag.over) {
      clearTimeout(timer);
      if (over) timer = setTimeout(() => linger(over), 700);
    }
    treeDrag.over = over;
    treeDrag.outside = !inside && canDropNoteItems(treeDrag.x, treeDrag.y);
  };
  const scroll = () => {
    const r = box.getBoundingClientRect();
    if (treeDrag.x >= r.left && treeDrag.x <= r.right) {
      const by = treeDrag.y < r.top + EDGE ? -8 : treeDrag.y > r.bottom - EDGE ? 8 : 0;
      if (by) {
        box.scrollTop += by;
        hover();
      }
    }
    frame = requestAnimationFrame(scroll);
  };
  const move = (m: PointerEvent) => {
    treeDrag.x = m.clientX;
    treeDrag.y = m.clientY;
    if (!treeDrag.active) {
      if (Math.hypot(m.clientX - x0, m.clientY - y0) < 6) return;
      const chosen = items();
      refs = chosen.refs;
      treeDrag.label = chosen.label;
      treeDrag.active = true;
      frame = requestAnimationFrame(scroll);
    }
    hover();
  };
  const stop = () => {
    clearTimeout(timer);
    cancelAnimationFrame(frame);
    treeDrag.active = treeDrag.outside = false;
    treeDrag.over = null;
    removeEventListener("pointermove", move);
    removeEventListener("pointerup", up);
    removeEventListener("pointercancel", stop);
    removeEventListener("keydown", key, { capture: true });
  };
  const up = () => {
    const { active, over, outside, x, y } = treeDrag;
    stop();
    if (!active) return;
    // The click that ends the drag must not open the note under the pointer.
    addEventListener("click", swallow, { capture: true, once: true });
    setTimeout(() => removeEventListener("click", swallow, { capture: true }), 0);
    if (over !== null) void moveItems(refs, over || null);
    else if (outside) dropNoteItems(refs, x, y);
  };
  const key = (k: KeyboardEvent) => {
    if (k.key !== "Escape" || !treeDrag.active) return;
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
