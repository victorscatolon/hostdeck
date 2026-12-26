/** Scrolls by lines with a finger, which goes on for a while when it leaves in motion. */
const SLOP = 8;
/** Of the speed that is left after each millisecond. */
const FRICTION = 0.996;
const SLOWEST = 0.05;

type Finger = Pick<PointerEvent, "pointerId" | "clientX" | "clientY" | "timeStamp">;

export class TouchScroll {
  #id: number | null = null;
  #moving = false;
  #y = 0;
  #at = 0;
  #rest = 0;
  /** Pixels in a millisecond. */
  #speed = 0;
  #frame = 0;

  /** `scroll` gets how many lines to go down, and where the finger is. */
  constructor(
    private readonly lineHeight: () => number,
    private readonly scroll: (lines: number, at: { clientX: number; clientY: number }) => void,
  ) {}

  down(e: Finger) {
    this.stop();
    // A second finger is not a scroll.
    this.#id = this.#id === null ? e.pointerId : null;
    this.#moving = false;
    this.#y = e.clientY;
    this.#at = e.timeStamp;
    this.#rest = this.#speed = 0;
  }
  move(e: Finger) {
    if (e.pointerId !== this.#id) return;
    const by = this.#y - e.clientY;
    if (!this.#moving && Math.abs(by) < SLOP) return;
    this.#moving = true;
    const time = Math.max(1, e.timeStamp - this.#at);
    this.#speed = 0.6 * (by / time) + 0.4 * this.#speed;
    this.#y = e.clientY;
    this.#at = e.timeStamp;
    this.#by(by, e);
  }
  /** Whether it was a scroll, and not a tap. */
  up(e: Finger): boolean {
    if (e.pointerId !== this.#id) return false;
    this.#id = null;
    // A finger that rested before leaving stops there.
    if (this.#moving && e.timeStamp - this.#at < 60) this.#coast({ clientX: e.clientX, clientY: e.clientY });
    return this.#moving;
  }
  cancel() {
    this.#id = null;
    this.stop();
  }
  stop() {
    cancelAnimationFrame(this.#frame);
  }

  #by(pixels: number, at: { clientX: number; clientY: number }) {
    const height = Math.max(1, this.lineHeight());
    this.#rest += pixels;
    const lines = Math.trunc(this.#rest / height);
    if (!lines) return;
    this.#rest -= lines * height;
    this.scroll(lines, at);
  }
  #coast(at: { clientX: number; clientY: number }) {
    let before = performance.now();
    const step = (now: number) => {
      const time = Math.max(0, now - before);
      before = now;
      this.#speed *= FRICTION ** time;
      if (Math.abs(this.#speed) < SLOWEST) return;
      this.#by(this.#speed * time, at);
      this.#frame = requestAnimationFrame(step);
    };
    this.#frame = requestAnimationFrame(step);
  }
}
