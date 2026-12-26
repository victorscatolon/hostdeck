import { describe, expect, it } from "vitest";
import { forDevice } from "@/i18n";
import { sequence, withModifiers } from "@/lib/touch-keys";

const none = { ctrl: false, alt: false };
const ctrl = { ctrl: true, alt: false };
const alt = { ctrl: false, alt: true };

describe("keys of the bar", () => {
  it("turns what is typed into what a terminal sends with Ctrl and Alt", () => {
    expect(withModifiers("c", ctrl)).toBe("\x03");
    expect(withModifiers("[", ctrl)).toBe("\x1b");
    expect(withModifiers(" ", ctrl)).toBe("\0");
    expect(withModifiers("b", alt)).toBe("\x1bb");
    expect(withModifiers("c", { ctrl: true, alt: true })).toBe("\x1b\x03");
    expect(withModifiers("c", none)).toBe("c");
  });
  it("leaves alone a word, a paste and an answer of the terminal", () => {
    expect(withModifiers("word", ctrl)).toBe("word");
    expect(withModifiers("\x1b[0n", alt)).toBe("\x1b[0n");
  });
  it("sends the arrows as the program asked for them", () => {
    expect(sequence("ArrowUp", none, false)).toBe("\x1b[A");
    expect(sequence("ArrowUp", none, true)).toBe("\x1bOA");
    expect(sequence("ArrowLeft", ctrl, true)).toBe("\x1b[1;5D");
    expect(sequence("PageUp", none, false)).toBe("\x1b[5~");
    expect(sequence("Delete", alt, false)).toBe("\x1b[3;3~");
    expect(sequence("Escape", none, false)).toBe("\x1b");
    expect(sequence("|", none, false)).toBe("|");
  });
});

describe("texts on a phone", () => {
  it("does not call it a computer, and leaves the other computers alone", () => {
    expect(forDevice({ a: ["This computer", "kept on this computer."], b: "another computer" })).toEqual({ a: ["This device", "kept on this device."], b: "another computer" });
    expect(forDevice("Só neste computador; outro computador")).toBe("Só neste aparelho; outro computador");
  });
});
