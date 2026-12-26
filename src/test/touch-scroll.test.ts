import { beforeEach, describe, expect, it, vi } from "vitest";
import { TouchScroll } from "@/lib/touch-scroll";

const finger = (clientY: number, timeStamp: number, pointerId = 1) => ({ pointerId, clientX: 5, clientY, timeStamp });
let lines = 0;
let scroll: TouchScroll;
beforeEach(() => {
  vi.useFakeTimers({ toFake: ["requestAnimationFrame", "cancelAnimationFrame", "performance"] });
  lines = 0;
  scroll = new TouchScroll(() => 20, (n) => (lines += n));
  return () => vi.useRealTimers();
});

describe("scrolling lines with a finger", () => {
  it("follows the finger line by line, keeping what is left of one", () => {
    scroll.down(finger(500, 0));
    for (let y = 490, t = 10; y >= 450; y -= 10, t += 10) scroll.move(finger(y, t));
    expect(lines).toBe(2);
    scroll.move(finger(440, 70));
    expect(lines).toBe(3);
    // It rested before leaving, so it stops there.
    expect(scroll.up(finger(440, 900))).toBe(true);
    vi.advanceTimersByTime(2000);
    expect(lines).toBe(3);
  });
  it("goes on by itself, slows down and stops, or stops with another touch", () => {
    const fling = () => {
      scroll.down(finger(100, 0));
      scroll.move(finger(140, 16));
      scroll.move(finger(200, 32));
      scroll.up(finger(200, 35));
    };
    fling();
    const left = lines;
    vi.advanceTimersByTime(5000);
    expect(lines).toBeLessThan(left - 5);
    const end = lines;
    vi.advanceTimersByTime(5000);
    expect(lines).toBe(end);
    fling();
    scroll.down(finger(200, 60));
    const touched = lines;
    vi.advanceTimersByTime(2000);
    expect(lines).toBe(touched);
  });
  it("leaves a tap and two fingers alone", () => {
    scroll.down(finger(100, 0));
    scroll.move(finger(104, 10));
    expect(scroll.up(finger(104, 20))).toBe(false);
    scroll.down(finger(100, 30));
    scroll.down(finger(100, 35, 2));
    scroll.move(finger(300, 50));
    expect(lines).toBe(0);
  });
});
