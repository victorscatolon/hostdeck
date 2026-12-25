/** The pointer of the remote computer as a CSS cursor. */
import type { RemoteCursor } from "./wire";

/** Browsers ignore a cursor larger than this. */
const LARGEST = 128;

export function cursorCss({ width, height, hotX, hotY, pixels }: RemoteCursor): string {
  if (!width || !height) return "none";
  const canvas = Object.assign(document.createElement("canvas"), { width, height });
  canvas.getContext("2d")?.putImageData(new ImageData(pixels, width, height), 0, 0);
  const scale = Math.min(1, LARGEST / Math.max(width, height));
  let picture = canvas;
  if (scale < 1) {
    picture = Object.assign(document.createElement("canvas"), { width: Math.max(1, Math.floor(width * scale)), height: Math.max(1, Math.floor(height * scale)) });
    picture.getContext("2d")?.drawImage(canvas, 0, 0, picture.width, picture.height);
  }
  const spot = (n: number, end: number) => Math.min(Math.floor(n * scale), end - 1);
  return `url(${picture.toDataURL()}) ${spot(hotX, picture.width)} ${spot(hotY, picture.height)}, default`;
}
