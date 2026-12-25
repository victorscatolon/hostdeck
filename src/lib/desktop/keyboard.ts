/**
 * Turns the browser's keys into those of the remote computer. RDP sends positions, and the remote layout does the rest. VNC sends
 * symbols, so accents and input methods are resolved here, by the browser, and arrive through `text`.
 */
import type { DesktopInput } from "@/ipc/bindings/DesktopInput";
import type { DesktopProtocol } from "@/ipc/bindings/DesktopProtocol";
import { comboFromEvent, isMac, isWindows } from "@/lib/combo";

type KeyInput = Extract<DesktopInput, { type: "key" }>;
type KeyLike = Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "metaKey" | "altKey" | "shiftKey" | "repeat" | "isComposing" | "keyCode">;
type Key = Pick<KeyInput, "code" | "key">;

/** The only combination that does not go to the remote computer: gives the keyboard back to the app. */
export const LEAVE_COMBO = "Mod+Alt+Enter";
/** AltGr also reports Ctrl and Alt, but it is typing. */
export const isLeave = (e: KeyboardEvent, mac = isMac) => comboFromEvent(e, mac) === LEAVE_COMBO && !e.getModifierState("AltGraph");
/** Combinations that paste on the remote computer, whatever its system is. */
export const isPaste = (e: Pick<KeyboardEvent, "code" | "key" | "ctrlKey" | "metaKey" | "shiftKey">) =>
  ((e.ctrlKey || e.metaKey) && (e.code === "KeyV" || e.key.toLowerCase() === "v")) || (e.shiftKey && e.key === "Insert");

const MODIFIERS = new Set(["Control", "Shift", "Alt", "AltGraph", "Meta", "CapsLock", "NumLock", "ScrollLock"]);
const printable = (key: string) => Array.from(key).length === 1;
/** On Windows, AltGr arrives as a Ctrl that nobody pressed and then the key itself, in the same instant. */
const ALTGR_DELAY = 50;

export interface KeyboardOptions {
  protocol: DesktopProtocol;
  send: (event: KeyInput, repeat: boolean) => void;
  mac?: boolean;
  windows?: boolean;
}

export class RemoteKeyboard {
  /** By position, with the symbol of when it was pressed: releasing Shift first must not change what is released. */
  readonly #held = new Map<string, Key>();
  /** Modifier that may turn out to be part of a symbol. */
  #withheld: { id: string; key: Key; used: boolean } | null = null;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #dead = false;
  readonly #symbols: boolean;
  readonly #mac: boolean;
  readonly #windows: boolean;
  readonly #send: KeyboardOptions["send"];

  constructor(o: KeyboardOptions) {
    this.#symbols = o.protocol === "vnc";
    this.#send = o.send;
    this.#mac = o.mac ?? isMac;
    this.#windows = o.windows ?? isWindows;
  }

  /** `false` when the browser must go on with the key, to compose a character. */
  down(e: KeyLike): boolean {
    const id = e.code || e.key;
    const key = { code: e.code, key: e.key };
    const modifier = MODIFIERS.has(e.key);
    if (this.#symbols && this.#composes(e, modifier)) return false;

    if (e.repeat && (modifier || (!this.#held.has(id) && !(this.#mac && e.metaKey)))) return true;
    if (this.#windows && e.code === "ControlLeft") {
      this.flush();
      this.#withheld = { id, key, used: false };
      this.#timer = setTimeout(() => this.flush(), ALTGR_DELAY);
      return true;
    }
    if (this.#mac && this.#symbols && e.key === "Alt") {
      // Option writes symbols on a Mac. On its own, or with a key that writes nothing, it is still Alt.
      this.flush();
      this.#withheld = { id, key, used: false };
      return true;
    }
    this.#settle(e, modifier);
    if (this.#mac && (e.key === "CapsLock" || (e.metaKey && !modifier))) {
      // macOS says nothing when these are released.
      this.#tap(key);
      return true;
    }
    if (!e.repeat) this.#release(id);
    this.#held.set(id, key);
    this.#send({ type: "key", ...key, down: true }, e.repeat);
    return true;
  }

  up(e: KeyLike) {
    const id = e.code || e.key;
    if (this.#withheld?.id === id) {
      if (this.#withheld.used) this.#drop();
      else this.flush();
    }
    if (this.#held.has(id)) this.#release(id);
    // Windows only tells when Print Screen is released, and macOS when Caps Lock is turned off.
    else if (e.key === "PrintScreen" || (this.#mac && e.key === "CapsLock")) this.#tap({ code: e.code, key: e.key });
    if (this.#mac && e.key === "Meta") for (const [held, k] of [...this.#held]) if (!MODIFIERS.has(k.key)) this.#release(held);
  }

  /** Characters the browser composed. */
  text(text: string) {
    this.#dead = false;
    for (const ch of text) this.#tap({ code: "", key: ch === "\n" ? "Enter" : ch });
  }

  /** Before anything else that depends on the modifiers, such as a click. */
  flush() {
    const waiting = this.#withheld;
    this.#drop();
    if (!waiting) return;
    this.#held.set(waiting.id, waiting.key);
    this.#send({ type: "key", ...waiting.key, down: true }, false);
  }

  /** Forgets what is held; whoever calls it sends `releaseAll`. */
  reset() {
    this.#drop();
    this.#held.clear();
    this.#dead = false;
  }

  #composes(e: KeyLike, modifier: boolean): boolean {
    // 229 is how WebKit marks a key that went to an input method, before the composition starts.
    // eslint-disable-next-line @typescript-eslint/no-deprecated
    if (e.isComposing || e.key === "Process" || e.keyCode === 229) return true;
    if (e.key === "Dead") {
      if (this.#withheld) this.#withheld.used = true;
      return (this.#dead = true);
    }
    if (!this.#dead || modifier) return false;
    this.#dead = false;
    return printable(e.key) && !e.ctrlKey && !e.metaKey;
  }

  #settle(e: KeyLike, modifier: boolean) {
    const waiting = this.#withheld;
    if (!waiting) return;
    if (waiting.key.key === "Control") {
      if (e.key === "AltGraph") this.#drop();
      else this.flush();
    } else if (printable(e.key) && !e.ctrlKey && !e.metaKey) waiting.used = true;
    else if (!modifier) this.flush();
  }
  #drop() {
    clearTimeout(this.#timer);
    this.#withheld = null;
  }
  #tap(key: Key) {
    this.#send({ type: "key", ...key, down: true }, false);
    this.#send({ type: "key", ...key, down: false }, false);
  }
  #release(id: string) {
    const key = this.#held.get(id);
    if (!key) return;
    this.#held.delete(id);
    this.#send({ type: "key", ...key, down: false }, false);
  }
}

/** For the combination the local system never lets through. */
export function ctrlAltDel(): KeyInput[] {
  const keys: Key[] = [{ code: "ControlLeft", key: "Control" }, { code: "AltLeft", key: "Alt" }, { code: "Delete", key: "Delete" }];
  return [...keys.map((k) => ({ type: "key" as const, ...k, down: true })), ...keys.reverse().map((k) => ({ type: "key" as const, ...k, down: false }))];
}
