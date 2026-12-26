/**
 * Fingers over the remote screen. One is the mouse: a tap clicks, a drag drags and holding is the right button. Two scroll what
 * is under them or, with the picture enlarged, move it; spreading them enlarges it.
 */
export interface Zoom {
  scale: number;
  x: number;
  y: number;
}
export const NO_ZOOM: Zoom = { scale: 1, x: 0, y: 0 };
const LARGEST = 6;
const SLOP = 10;
export const HOLD = 500;
/** Pixels of a finger for one step of the wheel. */
const STEP = 28;

type Point = { clientX: number; clientY: number };
export interface TouchActions {
  /** `buttons` as in `PointerEvent.buttons`. */
  pointer: (at: Point, buttons: number) => void;
  wheel: (at: Point, dx: number, dy: number) => void;
  zoom: (zoom: Zoom) => void;
}
type Finger = Point & { pointerId: number };

export class TouchMouse {
  readonly #fingers = new Map<number, Point>();
  readonly #do: TouchActions;
  /** The box where the picture is drawn; it is enlarged from its top left corner. */
  readonly #box: () => { left: number; top: number; width: number; height: number };
  #zoom = NO_ZOOM;
  #start: Point | null = null;
  #dragging = false;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #pair: { distance: number; x: number; y: number } | null = null;
  #rest = { x: 0, y: 0 };

  constructor(box: () => { left: number; top: number; width: number; height: number }, actions: TouchActions) {
    this.#box = box;
    this.#do = actions;
  }

  down(e: Finger) {
    this.#fingers.set(e.pointerId, { clientX: e.clientX, clientY: e.clientY });
    clearTimeout(this.#timer);
    if (this.#fingers.size === 1) {
      const at = { clientX: e.clientX, clientY: e.clientY };
      this.#start = at;
      this.#timer = setTimeout(() => {
        this.#start = null;
        this.#do.pointer(at, 2);
        this.#do.pointer(at, 0);
      }, HOLD);
    } else {
      if (this.#dragging) this.#do.pointer(e, 0);
      this.#dragging = false;
      this.#start = null;
      this.#pair = this.#fingers.size === 2 ? this.#measure() : null;
      this.#rest = { x: 0, y: 0 };
    }
  }
  move(e: Finger) {
    if (!this.#fingers.has(e.pointerId)) return;
    this.#fingers.set(e.pointerId, { clientX: e.clientX, clientY: e.clientY });
    if (this.#pair) return this.#moveTwo(this.#pair);
    if (this.#dragging) return this.#do.pointer(e, 1);
    if (!this.#start || Math.hypot(e.clientX - this.#start.clientX, e.clientY - this.#start.clientY) < SLOP) return;
    clearTimeout(this.#timer);
    // Pressed where the finger landed, not where the drag was noticed.
    this.#do.pointer(this.#start, 1);
    this.#dragging = true;
    this.#do.pointer(e, 1);
  }
  up(e: Finger) {
    clearTimeout(this.#timer);
    if (!this.#fingers.delete(e.pointerId)) return;
    if (this.#dragging) this.#do.pointer(e, 0);
    else if (this.#start) {
      this.#do.pointer(this.#start, 0);
      this.#do.pointer(this.#start, 1);
      this.#do.pointer(this.#start, 0);
    }
    this.#dragging = false;
    this.#start = this.#pair = null;
  }
  reset() {
    clearTimeout(this.#timer);
    this.#fingers.clear();
    this.#dragging = false;
    this.#start = this.#pair = null;
  }

  #measure() {
    const [a, b] = [...this.#fingers.values()];
    return { distance: Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY), x: (a.clientX + b.clientX) / 2, y: (a.clientY + b.clientY) / 2 };
  }
  #moveTwo(before: { distance: number; x: number; y: number }) {
    const now = this.#measure();
    const { left, top, width, height } = this.#box();
    const zoom = this.#zoom;
    const spread = Math.abs(now.distance - before.distance) > SLOP;
    if (zoom.scale === 1 && !spread) {
      this.#rest.x += before.x - now.x;
      this.#rest.y += before.y - now.y;
      const [dx, dy] = [Math.trunc(this.#rest.x / STEP), Math.trunc(this.#rest.y / STEP)];
      if (dx || dy) this.#do.wheel({ clientX: now.x, clientY: now.y }, dx, dy);
      this.#rest.x -= dx * STEP;
      this.#rest.y -= dy * STEP;
      this.#pair = { ...now, distance: before.distance };
      return;
    }
    const scale = Math.min(LARGEST, Math.max(1, zoom.scale * (now.distance / Math.max(1, before.distance))));
    // What is under the middle of the fingers stays there, and the picture never leaves its box.
    const place = (at: number, was: number, start: number, offset: number, size: number) => Math.min(0, Math.max(size * (1 - scale), at - start - ((was - start - offset) * scale) / zoom.scale));
    this.#zoom = { scale, x: place(now.x, before.x, left, zoom.x, width), y: place(now.y, before.y, top, zoom.y, height) };
    this.#do.zoom(this.#zoom);
    this.#pair = now;
  }
}
