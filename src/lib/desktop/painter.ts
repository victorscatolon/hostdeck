/** Draws the frames at the pace of the monitor and only then lets the core send more. */
import type { Frame, Size } from "./wire";

export class Painter {
  #waiting: { frame: Frame; drawn: () => void }[] = [];
  #request = 0;
  #shown = true;
  readonly #canvas: HTMLCanvasElement;
  readonly #context: CanvasRenderingContext2D | null;
  readonly #resized: (size: Size) => void;

  constructor(canvas: HTMLCanvasElement, resized: (size: Size) => void) {
    this.#canvas = canvas;
    this.#context = canvas.getContext("2d", { alpha: false });
    this.#resized = resized;
  }

  add(frame: Frame, drawn: () => void) {
    this.#waiting.push({ frame, drawn });
    this.#schedule();
  }

  /**
   * Hidden, the frames wait without being acknowledged, so the core stops at the second one. Shown again, they are drawn and
   * the core sends the current state of everything that changed.
   */
  set shown(shown: boolean) {
    this.#shown = shown;
    if (shown) this.#schedule();
    else {
      cancelAnimationFrame(this.#request);
      this.#request = 0;
    }
  }

  /** For a new session. */
  clear() {
    this.#waiting = [];
  }

  /** In a minimised window the browser itself holds the request until the window comes back. */
  #schedule() {
    if (this.#shown && this.#waiting.length && !this.#request) this.#request = requestAnimationFrame(() => this.#draw());
  }

  #draw() {
    this.#request = 0;
    const ready = this.#waiting;
    this.#waiting = [];
    for (const { frame, drawn } of ready) {
      const { width, height } = frame.screen;
      if (this.#canvas.width !== width || this.#canvas.height !== height) {
        // It also clears the canvas: the frame with a new size brings the whole screen.
        Object.assign(this.#canvas, { width, height });
        this.#resized({ width, height });
      }
      for (const r of frame.rects) this.#context?.putImageData(new ImageData(r.pixels, r.width, r.height), r.x, r.y);
      drawn();
    }
  }
}
