import { describe, expect, it } from "vitest";
import { startAt } from "@/lib/desktop/sound";
import { Buttons, Wheel } from "@/lib/desktop/pointer";
import { layout, pixelSide, resolutionFor, toRemote } from "@/lib/desktop/view";

const screen = { width: 1280, height: 800 };

describe("scale of the remote screen", () => {
  it("keeps the proportion and fits", () => {
    expect(layout(screen, { width: 640, height: 900 }, "fit", 1)).toEqual({ width: 640, height: 400, sharp: false });
    expect(layout(screen, { width: 2560, height: 1600 }, "fit", 1)).toEqual({ width: 2560, height: 1600, sharp: true });
  });
  it("at real size covers whole pixels of the monitor", () => {
    for (const ratio of [1, 1.25, 1.5, 1.75, 2, 3]) {
      const side = pixelSide(ratio) * ratio;
      expect(side).toBeCloseTo(Math.round(side), 9);
      expect(layout(screen, { width: 100, height: 100 }, "real", ratio).sharp).toBe(true);
    }
    expect(layout(screen, { width: 100, height: 100 }, "real", 2).width).toBe(1280);
  });
  it("does not stretch what the server rounded", () => {
    for (const ratio of [1, 1.25, 1.5, 2]) {
      const box = { width: 1003, height: 701 };
      const asked = resolutionFor(box, ratio);
      expect(asked.width % 2).toBe(0);
      const got = layout(asked, box, "match", ratio);
      expect(got.sharp).toBe(true);
      expect(got.width).toBeLessThanOrEqual(box.width);
      expect(got.height).toBeLessThanOrEqual(box.height);
    }
  });
  it("finds the pixel under the pointer in any scale and scroll", () => {
    for (const [scale, left, top] of [[1, 0, 0], [0.5, 40, 12.5], [1.333, -300, -75]]) {
      const drawn = { left, top, width: 1280 * scale, height: 800 * scale };
      for (const [x, y] of [[0, 0], [1, 799], [640, 401], [1279, 0]]) {
        expect(toRemote({ clientX: left + (x + 0.5) * scale, clientY: top + (y + 0.5) * scale }, drawn, screen)).toEqual({ x, y });
      }
    }
  });
  it("a drag that leaves the screen stops at the edge", () => {
    const drawn = { left: 10, top: 10, width: 640, height: 400 };
    expect(toRemote({ clientX: -50, clientY: 9999 }, drawn, screen)).toEqual({ x: 0, y: 799 });
  });
});

describe("mouse", () => {
  it("only sends buttons pressed over the screen", () => {
    const b = new Buttons();
    expect(b.update({ button: -1, buttons: 1 })).toBe(0);
    expect(b.update({ button: 2, buttons: 3 })).toBe(2);
    expect(b.update({ button: 1, buttons: 7 })).toBe(6);
    expect(b.update({ button: 2, buttons: 5 })).toBe(4);
  });
  it("a button still down does not come back after the release", () => {
    const b = new Buttons();
    b.update({ button: 0, buttons: 1 });
    b.reset();
    expect(b.update({ button: -1, buttons: 1 })).toBe(0);
    expect(b.update({ button: 0, buttons: 0 })).toBe(0);
    expect(b.update({ button: 0, buttons: 1 })).toBe(1);
  });
  it("adds up the fractions of the wheel in both axes", () => {
    const w = new Wheel();
    const move = (deltaX: number, deltaY: number, deltaMode = 0) => w.add({ deltaX, deltaY, deltaMode });
    expect(move(0, 60)).toBeNull();
    expect(move(0, 60)).toEqual({ dx: 0, dy: 1 });
    expect(move(0, 80)).toEqual({ dx: 0, dy: 1 });
    expect(move(-250, 0)).toEqual({ dx: -2, dy: 0 });
    // The other way starts from zero.
    expect(move(60, 0)).toBeNull();
    expect(move(0, 3, 1)).toEqual({ dx: 0, dy: 1 });
    expect(new Wheel().add({ deltaX: 0, deltaY: 53, deltaMode: 0, wheelDeltaY: -120 })).toEqual({ dx: 0, dy: 1 });
    expect(new Wheel().add({ deltaX: 0, deltaY: 1e6, deltaMode: 0 })).toEqual({ dx: 0, dy: 127 });
  });
});

it("sound waits a little at the start and skips what is late", () => {
  expect(startAt(5, 0)).toBeCloseTo(5.08);
  expect(startAt(5, 5.05)).toBe(5.05);
  expect(startAt(5, 5.9)).toBeNull();
});
