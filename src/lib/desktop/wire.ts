/** Reads the binary messages of a remote desktop. The format is described in `crates/desktop/src/wire.rs`. */
export interface Size {
  width: number;
  height: number;
}
export interface Rect extends Size {
  x: number;
  y: number;
}
export interface Frame {
  type: "frame";
  screen: Size;
  rects: (Rect & { pixels: Uint8ClampedArray<ArrayBuffer> })[];
}
export interface Sound {
  type: "sound";
  channels: number;
  rate: number;
  /** Signed 16-bit samples, interleaved. */
  samples: Int16Array<ArrayBuffer>;
}
/** A width of 0 hides the pointer. */
export interface RemoteCursor extends Size {
  type: "cursor";
  hotX: number;
  hotY: number;
  pixels: Uint8ClampedArray<ArrayBuffer>;
}
export type WireMessage = Frame | Sound | RemoteCursor;

const HEADER = 8;
const CURSOR_HEADER = 10;
/** An 8K screen, the largest the core accepts, in up to 33 rectangles. */
const MAX_FRAME = 7680 * 4320 * 3 + 33 * 8;

const broken = () => new Error("the core sent a picture that cannot be read");

/** Undoes an LZ4 block. The core wrote it, but a size that does not match still ends in an error, not in a wrong picture. */
export function decompress(input: Uint8Array, size: number): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(size);
  let from = 0;
  let to = 0;
  const length = (nibble: number) => {
    let n = nibble;
    if (nibble === 15)
      for (let more = 255; more === 255; n += more) {
        if (from >= input.length) throw broken();
        more = input[from++]!;
      }
    return n;
  };
  while (from < input.length) {
    const token = input[from++];
    const literals = length(token >> 4);
    if (from + literals > input.length || to + literals > size) throw broken();
    // For a few bytes the loop is faster than making a view.
    if (literals < 32) for (let i = 0; i < literals; i++) out[to + i] = input[from + i]!;
    else out.set(input.subarray(from, from + literals), to);
    from += literals;
    to += literals;
    if (from === input.length) break;

    const offset = input[from] | (input[from + 1] << 8);
    from += 2;
    const count = length(token & 15) + 4;
    const end = to + count;
    if (!offset || offset > to || end > size) throw broken();
    if (count < 32) for (; to < end; to++) out[to] = out[to - offset]!;
    else {
      // The source may overlap what is being written: what is ready doubles at each step.
      const start = to - offset;
      while (to < end) {
        const n = Math.min(to - start, end - to);
        out.copyWithin(to, start, start + n);
        to += n;
      }
    }
  }
  if (to !== size) throw broken();
  return out;
}

/** From three bytes per pixel to the four of the canvas. A whole word at a time is several times faster than by bytes. */
function opaque(rgb: Uint8Array): Uint8ClampedArray<ArrayBuffer> {
  const words = new Uint32Array(rgb.length / 3);
  for (let i = 0, at = 0; i < words.length; i++, at += 3) words[i] = 0xff000000 | (rgb[at + 2] << 16) | (rgb[at + 1] << 8) | rgb[at];
  return new Uint8ClampedArray(words.buffer);
}

/** The rectangles of a frame, whatever the encoding. */
function frameData(buffer: ArrayBuffer, view: DataView): Uint8Array<ArrayBuffer> {
  switch (view.getUint8(1)) {
    case 0:
      return new Uint8Array(buffer, HEADER);
    case 1: {
      const size = buffer.byteLength >= HEADER + 4 ? view.getUint32(HEADER, true) : 0;
      if (!size || size > MAX_FRAME) throw broken();
      return decompress(new Uint8Array(buffer, HEADER + 4), size);
    }
    default:
      throw broken();
  }
}

export function parseMessage(buffer: ArrayBuffer): WireMessage {
  const view = new DataView(buffer);
  if (buffer.byteLength < HEADER) throw broken();
  const u16 = (at: number) => view.getUint16(at, true);
  const bytes = (at: number, length: number) => {
    if (at + length > buffer.byteLength) throw broken();
    return new Uint8Array(buffer, at, length);
  };

  switch (view.getUint8(0)) {
    case 1: {
      const screen = { width: u16(4), height: u16(6) };
      const rects: Frame["rects"] = [];
      const data = frameData(buffer, view);
      const head = new DataView(data.buffer, data.byteOffset, data.length);
      let at = 0;
      for (let left = u16(2); left > 0; left--) {
        if (at + 8 > data.length) throw broken();
        const [x, y, width, height] = [0, 2, 4, 6].map((n) => head.getUint16(at + n, true)) as [number, number, number, number];
        const rect = { x, y, width, height };
        if (rect.x + rect.width > screen.width || rect.y + rect.height > screen.height) throw broken();
        const end = at + 8 + width * height * 3;
        if (end > data.length) throw broken();
        // `ImageData` refuses an empty picture.
        if (width && height) rects.push({ ...rect, pixels: opaque(data.subarray(at + 8, end)) });
        at = end;
      }
      return { type: "frame", screen, rects };
    }
    case 2: {
      const channels = view.getUint8(1);
      // Only whole samples of every channel.
      const count = channels ? Math.floor((buffer.byteLength - HEADER) / (2 * channels)) * channels : 0;
      return { type: "sound", channels, rate: view.getUint32(4, true), samples: new Int16Array(buffer, HEADER, count) };
    }
    case 3: {
      if (buffer.byteLength < CURSOR_HEADER) throw broken();
      const size = { width: u16(6), height: u16(8) };
      return { type: "cursor", hotX: u16(2), hotY: u16(4), ...size, pixels: new Uint8ClampedArray(bytes(CURSOR_HEADER, size.width * size.height * 4)) };
    }
    default:
      throw broken();
  }
}
