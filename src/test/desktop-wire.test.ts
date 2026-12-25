import { describe, expect, it } from "vitest";
import { parseMessage } from "@/lib/desktop/wire";

const bytes = (...parts: (number | number[])[]) => new Uint8Array(parts.flat()).buffer;
const u16 = (n: number) => [n & 255, n >> 8];
const pixel = (v: number) => [v, v, v, 255];

describe("messages of a remote desktop", () => {
  it("reads every rectangle of a frame", () => {
    const m = parseMessage(bytes(1, 0, u16(2), u16(300), u16(200), u16(299), u16(5), u16(1), u16(2), pixel(1), pixel(2), u16(0), u16(0), u16(1), u16(1), pixel(3)));
    if (m.type !== "frame") throw new Error(m.type);
    expect(m.screen).toEqual({ width: 300, height: 200 });
    expect(m.rects.map(({ pixels, ...r }) => [r, [...pixels]])).toEqual([
      [{ x: 299, y: 5, width: 1, height: 2 }, [...pixel(1), ...pixel(2)]],
      [{ x: 0, y: 0, width: 1, height: 1 }, pixel(3)],
    ]);
  });
  it("reads sound, without half samples, and cursors", () => {
    expect(parseMessage(bytes(2, 2, 0, 0, [0x44, 0xac, 0, 0], u16(1), [0xff, 0xff], u16(2)))).toEqual({ type: "sound", channels: 2, rate: 44_100, samples: new Int16Array([1, -1]) });
    expect(parseMessage(bytes(3, 0, u16(1), u16(2), u16(1), u16(1), pixel(9)))).toMatchObject({ type: "cursor", hotX: 1, hotY: 2, width: 1, height: 1 });
    expect(parseMessage(bytes(3, 0, u16(0), u16(0), u16(0), u16(0)))).toMatchObject({ width: 0 });
  });
  it.each([
    ["empty", bytes()],
    ["of an unknown kind", bytes(9, 0, 0, 0, 0, 0, 0, 0)],
    ["with an unknown encoding", bytes(1, 1, 0, 0, 0, 0, 0, 0)],
    ["without the announced rectangle", bytes(1, 0, u16(1), u16(9), u16(9))],
    ["with missing pixels", bytes(1, 0, u16(1), u16(9), u16(9), u16(0), u16(0), u16(2), u16(1), pixel(1))],
    ["outside the screen", bytes(1, 0, u16(1), u16(1), u16(1), u16(1), u16(0), u16(1), u16(1), pixel(1))],
    ["with half a cursor", bytes(3, 0, u16(0), u16(0), u16(2), u16(2), pixel(1))],
  ])("refuses a message %s", (_, message) => {
    expect(() => parseMessage(message)).toThrow();
  });
});
