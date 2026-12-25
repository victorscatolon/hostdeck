import { describe, expect, it } from "vitest";
import { decompress, parseMessage } from "@/lib/desktop/wire";

const bytes = (...parts: (number | number[])[]) => new Uint8Array(parts.flat()).buffer;
const u16 = (n: number) => [n & 255, n >> 8];
const rgb = (v: number) => [v, v + 1, v + 2];
const pixel = (v: number) => [...rgb(v), 255];

describe("messages of a remote desktop", () => {
  it("reads every rectangle of a frame", () => {
    const m = parseMessage(bytes(1, 0, u16(2), u16(300), u16(200), u16(299), u16(5), u16(1), u16(2), rgb(1), rgb(2), u16(0), u16(0), u16(1), u16(1), rgb(3)));
    if (m.type !== "frame") throw new Error(m.type);
    expect(m.screen).toEqual({ width: 300, height: 200 });
    expect(m.rects.map(({ pixels, ...r }) => [r, [...pixels]])).toEqual([
      [{ x: 299, y: 5, width: 1, height: 2 }, [...pixel(1), ...pixel(2)]],
      [{ x: 0, y: 0, width: 1, height: 1 }, pixel(3)],
    ]);
  });
  it("reads a compressed frame", () => {
    // The size of the rectangles, then 11 literals and a match that repeats the pixel over itself.
    const m = parseMessage(bytes(1, 1, u16(1), u16(40), u16(1), [128, 0, 0, 0], 0xbf, u16(0), u16(0), u16(40), u16(1), rgb(7), u16(3), 93, 0x50, 8, 9, rgb(7)));
    if (m.type !== "frame") throw new Error(m.type);
    expect([...m.rects[0].pixels]).toEqual(Array<number[]>(40).fill(pixel(7)).flat());
  });
  it("undoes LZ4 with long runs, and refuses what does not match", () => {
    // 1 literal, match of 19 + 255 + 6 at distance 1, and the 5 final literals.
    const block = new Uint8Array([0x1f, 9, 1, 0, 255, 6, 0x50, 1, 2, 3, 4, 5]);
    expect([...decompress(block, 286)]).toEqual([...Array<number>(281).fill(9), 1, 2, 3, 4, 5]);
    for (const size of [0, 285, 287]) expect(() => decompress(block, size)).toThrow();
    for (let n = 1; n < block.length; n++) expect(() => decompress(block.subarray(0, n), 286)).toThrow();
    expect(() => decompress(new Uint8Array([0x10, 9, 2, 0, 0]), 5)).toThrow();
  });
  it("reads sound, without half samples, and cursors", () => {
    expect(parseMessage(bytes(2, 2, 0, 0, [0x44, 0xac, 0, 0], u16(1), [0xff, 0xff], u16(2)))).toEqual({ type: "sound", channels: 2, rate: 44_100, samples: new Int16Array([1, -1]) });
    expect(parseMessage(bytes(3, 0, u16(1), u16(2), u16(1), u16(1), pixel(9)))).toMatchObject({ type: "cursor", hotX: 1, hotY: 2, width: 1, height: 1 });
    expect(parseMessage(bytes(3, 0, u16(0), u16(0), u16(0), u16(0)))).toMatchObject({ width: 0 });
  });
  it.each([
    ["empty", bytes()],
    ["of an unknown kind", bytes(9, 0, 0, 0, 0, 0, 0, 0)],
    ["with an unknown encoding", bytes(1, 2, 0, 0, 0, 0, 0, 0)],
    ["without the announced rectangle", bytes(1, 0, u16(1), u16(9), u16(9))],
    ["with missing pixels", bytes(1, 0, u16(1), u16(9), u16(9), u16(0), u16(0), u16(2), u16(1), rgb(1))],
    ["outside the screen", bytes(1, 0, u16(1), u16(1), u16(1), u16(1), u16(0), u16(1), u16(1), rgb(1))],
    ["with half a cursor", bytes(3, 0, u16(0), u16(0), u16(2), u16(2), pixel(1))],
  ])("refuses a message %s", (_, message) => {
    expect(() => parseMessage(message)).toThrow();
  });
});
