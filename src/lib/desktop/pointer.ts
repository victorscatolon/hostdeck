/** What the mouse sends: buttons pressed on the screen and whole steps of the wheel. */

/** From `MouseEvent.button` to its bit in `MouseEvent.buttons`. */
const BIT = [1, 4, 2, 8, 16];

/** Only counts a button pressed over the screen, and forgets it when everything is released. */
export class Buttons {
  #held = 0;
  /** Bits to send for this event. In pointer events, `button` is -1 when only the position changed. */
  update(e: { button: number; buttons: number }): number {
    this.#held = (this.#held | (BIT[e.button] ?? 0)) & e.buttons;
    return this.#held;
  }
  reset() {
    this.#held = 0;
  }
}

/** One step of a common mouse wheel, in each unit a browser may use. */
const WHEEL_DELTA = 120;
const STEP = [100, 3, 1];
interface WheelLike {
  deltaX: number;
  deltaY: number;
  deltaMode: number;
  /** Not in the standard, but in every engine; it does not change with the scale of the system. */
  wheelDeltaX?: number;
  wheelDeltaY?: number;
}

/** A touchpad moves by fractions, which add up until they make a step. */
export class Wheel {
  #x = 0;
  #y = 0;
  add(e: WheelLike): { dx: number; dy: number } | null {
    const steps = (delta: number, legacy: number | undefined) => (legacy ? -legacy / WHEEL_DELTA : delta / (STEP[e.deltaMode] ?? 1));
    const sum = (before: number, now: number) => (before * now < 0 ? now : before + now);
    this.#x = sum(this.#x, steps(e.deltaX, e.wheelDeltaX));
    this.#y = sum(this.#y, steps(e.deltaY, e.wheelDeltaY));
    const take = (n: number) => Math.min(127, Math.max(-127, Math.trunc(n))) || 0;
    const [dx, dy] = [take(this.#x), take(this.#y)];
    if (!dx && !dy) return null;
    this.#x %= 1;
    this.#y %= 1;
    return { dx, dy };
  }
}
