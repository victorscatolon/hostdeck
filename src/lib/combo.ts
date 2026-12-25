/** Shortcuts in the format "Mod+Shift+K"; `Mod` is Cmd on macOS and Ctrl elsewhere. */
export const isMac = typeof navigator !== "undefined" && /Mac/i.test(navigator.userAgent);
export const isWindows = typeof navigator !== "undefined" && /Windows/i.test(navigator.userAgent);

const NAMED: Record<string, string> = {
  " ": "Space",
  ArrowLeft: "Left",
  ArrowRight: "Right",
  ArrowUp: "Up",
  ArrowDown: "Down",
  Escape: "Esc",
};
const MODIFIERS = new Set(["Control", "Shift", "Alt", "Meta", "AltGraph"]);

type KeyLike = Pick<KeyboardEvent, "key" | "code" | "ctrlKey" | "metaKey" | "altKey" | "shiftKey">;

export function comboFromEvent(e: KeyLike, mac = isMac): string | null {
  if (MODIFIERS.has(e.key) || e.key === "Dead" || e.key === "Process") return null;
  const mods: string[] = [];
  if (mac ? e.metaKey : e.ctrlKey) mods.push("Mod");
  if (mac && e.ctrlKey) mods.push("Ctrl");
  if (!mac && e.metaKey) mods.push("Meta");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  // With modifiers, the physical key prevents Shift+1 from becoming "!" depending on the layout.
  const digit = /^(?:Digit|Numpad)(\d)$/.exec(e.code);
  const key = digit && mods.length ? digit[1] : (NAMED[e.key] ?? (e.key.length === 1 ? e.key.toUpperCase() : e.key));
  return [...mods, key].join("+");
}

const ORDER = ["Mod", "Ctrl", "Meta", "Alt", "Shift"];

export function normalizeCombo(text: string): string {
  const parts = text.split("+").map((p) => p.trim()).filter(Boolean);
  const key = parts.filter((p) => !ORDER.includes(p)).at(-1) ?? "";
  return [...ORDER.filter((m) => parts.includes(m)), key.length === 1 ? key.toUpperCase() : key].join("+");
}

/** A global combination needs a modifier or a function key, so as not to steal typing. */
export const isValidCombo = (combo: string) =>
  /^F([1-9]|1\d|2[0-4])$/.test(combo.split("+").at(-1) ?? "") || /(^|\+)(Mod|Ctrl|Alt|Meta)\+/.test(combo);

export function displayCombo(combo: string, mac = isMac): string {
  if (!combo) return "";
  if (!mac) return combo.replace("Mod", "Ctrl");
  const glyph: Record<string, string> = { Mod: "⌘", Ctrl: "⌃", Alt: "⌥", Shift: "⇧" };
  return combo.split("+").map((p) => glyph[p] ?? p).join("");
}
