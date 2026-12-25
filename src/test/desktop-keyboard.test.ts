import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ctrlAltDel, isLeave, isPaste, RemoteKeyboard, type KeyboardOptions } from "@/lib/desktop/keyboard";

type Extra = Partial<KeyboardEvent>;
const ev = (code: string, key: string, extra: Extra = {}) => ({ code, key, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, repeat: false, isComposing: false, keyCode: 0, ...extra });

function setup(options: Partial<KeyboardOptions> = {}) {
  const sent: string[] = [];
  const kb = new RemoteKeyboard({ protocol: "vnc", mac: false, windows: false, ...options, send: (e, repeat) => sent.push(`${e.down ? "+" : "-"}${options.protocol === "rdp" ? e.code : e.key}${repeat ? "*" : ""}`) });
  return {
    kb,
    down: (code: string, key: string, extra?: Extra) => kb.down(ev(code, key, extra)),
    up: (code: string, key: string, extra?: Extra) => kb.up(ev(code, key, extra)),
    take: () => sent.splice(0).join(" "),
  };
}
beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("keyboard of a remote desktop", () => {
  it("releases the symbol that was pressed, whatever happened to Shift", () => {
    const k = setup();
    k.down("ShiftLeft", "Shift");
    k.down("KeyA", "A");
    k.up("ShiftLeft", "Shift");
    k.up("KeyA", "a");
    expect(k.take()).toBe("+Shift +A -Shift -A");
  });
  it("repeats keys but not modifiers, nor a key held since before the focus", () => {
    const k = setup();
    k.down("ShiftLeft", "Shift");
    k.down("ShiftLeft", "Shift", { repeat: true });
    k.down("KeyB", "b", { repeat: true });
    k.down("KeyA", "a");
    k.down("KeyA", "a", { repeat: true });
    expect(k.take()).toBe("+Shift +a +a*");
    k.kb.reset();
    k.down("KeyA", "a", { repeat: true });
    k.up("KeyA", "a");
    expect(k.take()).toBe("");
  });
  it("a press whose release was lost is released first", () => {
    const k = setup();
    k.down("KeyA", "a");
    k.down("KeyA", "A");
    expect(k.take()).toBe("+a -a +A");
  });
  it("AltGr on Windows comes without the Ctrl nobody pressed", () => {
    const k = setup({ windows: true });
    k.down("ControlLeft", "Control");
    k.down("AltRight", "AltGraph");
    k.down("KeyQ", "/", { ctrlKey: true, altKey: true });
    k.up("KeyQ", "/");
    k.up("ControlLeft", "Control");
    k.up("AltRight", "AltGraph");
    expect(k.take()).toBe("+AltGraph +/ -/ -AltGraph");
  });
  it("a real Ctrl on Windows arrives before the next key, or by itself", () => {
    const k = setup({ windows: true });
    k.down("ControlLeft", "Control");
    k.down("KeyC", "c", { ctrlKey: true });
    expect(k.take()).toBe("+Control +c");
    k.kb.reset();
    k.down("ControlLeft", "Control");
    expect(k.take()).toBe("");
    vi.advanceTimersByTime(60);
    expect(k.take()).toBe("+Control");
    k.kb.reset();
    k.down("ControlLeft", "Control");
    k.up("ControlLeft", "Control");
    expect(k.take()).toBe("+Control -Control");
  });
  it("in VNC the browser composes accents, and the text is sent", () => {
    const k = setup();
    expect(k.down("BracketLeft", "Dead")).toBe(false);
    expect(k.down("ShiftLeft", "Shift")).toBe(true);
    expect(k.down("KeyA", "A")).toBe(false);
    k.kb.text("Á");
    k.up("KeyA", "A");
    expect(k.take()).toBe("+Shift +Á -Á");
    expect(k.down("KeyB", "b")).toBe(true);
  });
  it("in VNC an input method keeps its keys", () => {
    const k = setup();
    expect(k.down("KeyN", "Process")).toBe(false);
    expect(k.down("Enter", "Enter", { isComposing: true })).toBe(false);
    k.kb.text("日本");
    expect(k.take()).toBe("+日 -日 +本 -本");
  });
  it("a key that writes nothing after an accent goes as it is", () => {
    const k = setup();
    k.down("BracketLeft", "Dead");
    expect(k.down("Backspace", "Backspace")).toBe(true);
    expect(k.down("KeyA", "a")).toBe(true);
    expect(k.take()).toBe("+Backspace +a");
  });
  it("in RDP an accent is only a position", () => {
    const k = setup({ protocol: "rdp" });
    expect(k.down("BracketLeft", "Dead")).toBe(true);
    k.up("BracketLeft", "Dead");
    expect(k.take()).toBe("+BracketLeft -BracketLeft");
  });
  it("macOS loses releases while Command is held", () => {
    const k = setup({ mac: true });
    k.down("KeyX", "x");
    k.down("MetaLeft", "Meta", { metaKey: true });
    k.down("KeyC", "c", { metaKey: true });
    k.up("MetaLeft", "Meta");
    expect(k.take()).toBe("+x +Meta +c -c -Meta -x");
  });
  it("Option on a Mac writes symbols in VNC, and is Alt for the rest", () => {
    const k = setup({ mac: true });
    k.down("AltLeft", "Alt");
    k.down("KeyQ", "@", { altKey: true });
    k.up("KeyQ", "@");
    k.up("AltLeft", "Alt");
    expect(k.take()).toBe("+@ -@");
    k.down("AltLeft", "Alt");
    k.down("Tab", "Tab", { altKey: true });
    k.up("AltLeft", "Alt");
    expect(k.take()).toBe("+Alt +Tab -Alt");
    k.down("AltLeft", "Alt");
    k.up("AltLeft", "Alt");
    expect(k.take()).toBe("+Alt -Alt");
  });
  it("Print Screen only tells when it is released", () => {
    const k = setup();
    k.up("PrintScreen", "PrintScreen");
    expect(k.take()).toBe("+PrintScreen -PrintScreen");
  });
  it("one combination leaves, and AltGr+Enter is not it", () => {
    const enter = (altGraph: boolean) => ({ ...ev("Enter", "Enter", { ctrlKey: true, altKey: true }), getModifierState: (k: string) => altGraph && k === "AltGraph" }) as unknown as KeyboardEvent;
    expect(isLeave(enter(false), false)).toBe(true);
    expect(isLeave(enter(true), false)).toBe(false);
  });
  it("recognises a paste, and releases Ctrl+Alt+Del in the reverse order", () => {
    expect(isPaste(ev("KeyV", "v", { ctrlKey: true }))).toBe(true);
    expect(isPaste(ev("Insert", "Insert", { shiftKey: true }))).toBe(true);
    expect(isPaste(ev("KeyV", "v"))).toBe(false);
    expect(ctrlAltDel().map((k) => (k.down ? "+" : "-") + k.code)).toEqual(["+ControlLeft", "+AltLeft", "+Delete", "-Delete", "-AltLeft", "-ControlLeft"]);
  });
});
