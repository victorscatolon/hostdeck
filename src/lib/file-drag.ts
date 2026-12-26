/**
 * Dragging files between panes and from the system. With `onDragDropEvent` active, WebView2
 * blocks HTML5 native dragging, so between panes we use pointer events.
 */
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { reactive } from "vue";
import type { FileEntry } from "@/ipc/bindings/FileEntry";
import type { FileRef } from "@/ipc/bindings/FileRef";
import { baseName } from "./paths";
import { isAndroid, isTouch } from "./platform";

export interface DropItem {
  ref: FileRef;
  name: string;
}
export interface DropPanel {
  /** Open folder; `null` while loading or with an error. */
  dir: () => FileRef | null;
  drop: (items: DropItem[], target: FileRef) => void;
}

const panels = new Map<string, DropPanel>();
let unlisten: Promise<() => void> | null = null;

/** Visual state of the drag in progress. */
export const drag = reactive({
  active: false,
  label: "",
  x: 0,
  y: 0,
  overPanel: null as string | null,
  /** Subfolder under the pointer, if any. */
  overDir: null as string | null,
});

export function registerPanel(id: string, panel: DropPanel): () => void {
  panels.set(id, panel);
  if (!isAndroid) unlisten ??= listenSystem();
  return () => {
    panels.delete(id);
    if (panels.size) return;
    void unlisten?.then((off) => off());
    unlisten = null;
  };
}

function hover(x: number, y: number): FileRef | null {
  const el = document.elementFromPoint(x, y);
  const id = el?.closest<HTMLElement>("[data-drop-panel]")?.dataset.dropPanel ?? null;
  const dir = (id && panels.get(id)?.dir()) || null;
  drag.overPanel = dir ? id : null;
  drag.overDir = dir ? (el?.closest<HTMLElement>("[data-drop-dir]")?.dataset.dropDir ?? null) : null;
  return dir && { side: dir.side, path: drag.overDir ?? dir.path };
}
function finish(x: number, y: number, items: DropItem[]) {
  const target = hover(x, y);
  const id = drag.overPanel;
  reset();
  if (target && id) panels.get(id)?.drop(items, target);
}
function reset() {
  drag.active = false;
  drag.overPanel = drag.overDir = null;
}

function listenSystem(): Promise<() => void> {
  return getCurrentWebview().onDragDropEvent(({ payload }) => {
    if (payload.type === "leave") return reset();
    // The position comes in physical pixels; the ratio changes with the monitor or the zoom.
    const { x, y } = payload.position.toLogical(devicePixelRatio);
    if (payload.type === "drop") {
      finish(x, y, payload.paths.map((path) => ({ ref: { side: { type: "local" }, path }, name: baseName(path) })));
    } else hover(x, y);
  });
}

/** Starts when the pointer moves a few pixels, so as not to get in the way of clicks. */
export function startFileDrag(e: PointerEvent, from: FileRef, entries: () => FileEntry[], label: (n: number) => string) {
  if (e.button !== 0 || isTouch(e)) return;
  const { clientX: x0, clientY: y0 } = e;
  let items: FileEntry[] = [];
  const move = (m: PointerEvent) => {
    if (!drag.active) {
      if (Math.hypot(m.clientX - x0, m.clientY - y0) < 6) return;
      items = entries();
      if (!items.length) return stop();
      drag.active = true;
      drag.label = items.length === 1 ? items[0].name : label(items.length);
    }
    drag.x = m.clientX;
    drag.y = m.clientY;
    hover(m.clientX, m.clientY);
  };
  const up = (u: PointerEvent) => {
    const dragging = drag.active;
    stop();
    if (dragging) finish(u.clientX, u.clientY, items.map((i) => ({ ref: { side: from.side, path: i.path }, name: i.name })));
  };
  const key = (k: KeyboardEvent) => {
    if (k.key !== "Escape" || !drag.active) return;
    k.stopPropagation();
    stop();
    reset();
  };
  const cancel = () => {
    stop();
    reset();
  };
  function stop() {
    removeEventListener("pointermove", move);
    removeEventListener("pointerup", up);
    removeEventListener("pointercancel", cancel);
    removeEventListener("keydown", key, { capture: true });
  }
  addEventListener("pointermove", move);
  addEventListener("pointerup", up);
  addEventListener("pointercancel", cancel);
  addEventListener("keydown", key, { capture: true });
}
