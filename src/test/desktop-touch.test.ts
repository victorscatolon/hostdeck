import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { HOLD, TouchMouse, type Zoom } from "@/lib/desktop/touch";

let log: string[] = [];
let zoom: Zoom | undefined;
const finger = (x: number, y: number, pointerId = 1) => ({ clientX: x, clientY: y, pointerId });
const make = () =>
  new TouchMouse(() => ({ left: 0, top: 0, width: 400, height: 300 }), {
    pointer: (at, buttons) => log.push(`${at.clientX},${at.clientY} ${buttons}`),
    wheel: (_, dx, dy) => log.push(`wheel ${dx},${dy}`),
    zoom: (value) => (zoom = value),
  });
beforeEach(() => {
  vi.useFakeTimers();
  log = [];
  zoom = undefined;
});
afterEach(() => vi.useRealTimers());

describe("fingers over a remote screen", () => {
  it("clicks with a tap", () => {
    const touch = make();
    touch.down(finger(10, 20));
    touch.move(finger(13, 22));
    touch.up(finger(13, 22));
    vi.advanceTimersByTime(HOLD * 2);
    expect(log).toEqual(["10,20 0", "10,20 1", "10,20 0"]);
  });
  it("drags from where the finger landed", () => {
    const touch = make();
    touch.down(finger(10, 20));
    touch.move(finger(40, 20));
    touch.up(finger(50, 20));
    expect(log).toEqual(["10,20 1", "40,20 1", "50,20 0"]);
  });
  it("uses the right button when held, and nothing on letting go", () => {
    const touch = make();
    touch.down(finger(10, 20));
    vi.advanceTimersByTime(HOLD);
    touch.up(finger(10, 20));
    expect(log).toEqual(["10,20 2", "10,20 0"]);
  });
  it("scrolls with two fingers, and never clicks", () => {
    const touch = make();
    touch.down(finger(100, 200, 1));
    touch.down(finger(150, 200, 2));
    for (let y = 190; y >= 140; y -= 10) {
      touch.move(finger(100, y, 1));
      touch.move(finger(150, y, 2));
    }
    touch.up(finger(100, 140, 1));
    touch.up(finger(150, 140, 2));
    expect(log).toEqual(["wheel 0,1", "wheel 0,1"]);
  });
  it("lets go of what it was dragging when a second finger lands", () => {
    const touch = make();
    touch.down(finger(10, 20));
    touch.move(finger(40, 20));
    touch.down(finger(90, 90, 2));
    expect(log.at(-1)).toBe("90,90 0");
  });
  it("enlarges the picture around the fingers and keeps it inside its box", () => {
    const touch = make();
    touch.down(finger(150, 150, 1));
    touch.down(finger(250, 150, 2));
    touch.move(finger(100, 150, 1));
    touch.move(finger(300, 150, 2));
    expect(zoom?.scale).toBeCloseTo(2);
    expect(zoom?.x).toBeCloseTo(-200);
    expect(zoom?.y).toBeCloseTo(-150);
    // Both move far to the right: the left edge stops at the edge of the box.
    touch.move(finger(900, 150, 1));
    touch.move(finger(1100, 150, 2));
    expect(zoom!.x).toBeLessThanOrEqual(0);
    // Closing the fingers brings back the whole picture.
    touch.move(finger(1099, 150, 1));
    expect(zoom).toEqual({ scale: 1, x: 0, y: 0 });
  });
});
