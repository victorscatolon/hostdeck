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

const broken = () => new Error("the core sent a picture that cannot be read");

/** The pixels are views of the message, not copies. */
export function parseMessage(buffer: ArrayBuffer): WireMessage {
  const view = new DataView(buffer);
  if (buffer.byteLength < HEADER) throw broken();
  const u16 = (at: number) => view.getUint16(at, true);
  const pixels = (at: number, { width, height }: Size) => {
    const length = width * height * 4;
    if (at + length > buffer.byteLength) throw broken();
    return new Uint8ClampedArray(buffer, at, length);
  };

  switch (view.getUint8(0)) {
    case 1: {
      if (view.getUint8(1) !== 0) throw broken();
      const screen = { width: u16(4), height: u16(6) };
      const rects: Frame["rects"] = [];
      let at = HEADER;
      for (let left = u16(2); left > 0; left--) {
        if (at + 8 > buffer.byteLength) throw broken();
        const rect = { x: u16(at), y: u16(at + 2), width: u16(at + 4), height: u16(at + 6) };
        if (rect.x + rect.width > screen.width || rect.y + rect.height > screen.height) throw broken();
        const data = pixels(at + 8, rect);
        at += 8 + data.length;
        // `ImageData` refuses an empty picture.
        if (data.length) rects.push({ ...rect, pixels: data });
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
      return { type: "cursor", hotX: u16(2), hotY: u16(4), ...size, pixels: pixels(CURSOR_HEADER, size) };
    }
    default:
      throw broken();
  }
}
