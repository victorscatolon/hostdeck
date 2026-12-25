/** Where the remote screen is drawn and which of its pixels is under the pointer. */
import type { Size } from "./wire";

/** `match` also asks the remote computer for the resolution of the pane. */
export type ScaleMode = "fit" | "real" | "match";
export const SCALE_MODES: readonly ScaleMode[] = ["fit", "real", "match"];

/**
 * Side of a remote pixel at real size, in CSS pixels. It always covers a whole number of pixels of the monitor, the closest to
 * one CSS pixel: anything in between would blur the text.
 */
export const pixelSide = (ratio: number) => Math.max(1, Math.ceil(ratio - 0.5)) / ratio;

/** Leftover accepted before stretching: servers round the size they are asked for. */
const ALMOST = 1.01;

/** Size of the canvas in CSS pixels. `sharp` when each remote pixel covers whole pixels of the monitor. */
export function layout(screen: Size, box: Size, mode: ScaleMode, ratio: number): Size & { sharp: boolean } {
  const side = pixelSide(ratio);
  const fit = Math.min(box.width / screen.width, box.height / screen.height);
  const scale = mode === "real" || (fit >= side && fit < side * ALMOST) ? side : fit;
  // Aligned to the pixels of the monitor, so that the edges are not blurred either.
  const align = (n: number) => Math.max(1, Math.round(n * scale * ratio)) / ratio;
  return { width: align(screen.width), height: align(screen.height), sharp: Number.isInteger(Math.round(scale * ratio * 1e6) / 1e6) };
}

const LARGEST = 8192;
const SMALLEST = 200;
/** Resolution that fills the box at real size. */
export function resolutionFor(box: Size, ratio: number): Size {
  const side = pixelSide(ratio);
  const count = (n: number) => Math.min(LARGEST, Math.max(SMALLEST, Math.floor(n / side + 1e-6)));
  // RDP only takes even widths.
  return { width: count(box.width) & ~1, height: count(box.height) };
}

const clamp = (n: number, end: number) => Math.min(Math.max(Math.floor(n), 0), end - 1);
/** `drawn` is the canvas on the page, so scrolling and any scale are already in it. A drag may leave it. */
export function toRemote(point: { clientX: number; clientY: number }, drawn: { left: number; top: number } & Size, screen: Size) {
  return {
    x: clamp(((point.clientX - drawn.left) * screen.width) / drawn.width, screen.width),
    y: clamp(((point.clientY - drawn.top) * screen.height) / drawn.height, screen.height),
  };
}
