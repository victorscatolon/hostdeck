/** Keys that the keyboard of a phone does not have, and Ctrl and Alt that wait for the next key. */
export interface TouchKey {
  key: string;
  code: string;
  label: string;
}
export const TOUCH_KEYS: TouchKey[] = [
  { key: "Escape", code: "Escape", label: "Esc" },
  { key: "Tab", code: "Tab", label: "Tab" },
  { key: "ArrowUp", code: "ArrowUp", label: "↑" },
  { key: "ArrowDown", code: "ArrowDown", label: "↓" },
  { key: "ArrowLeft", code: "ArrowLeft", label: "←" },
  { key: "ArrowRight", code: "ArrowRight", label: "→" },
  { key: "/", code: "Slash", label: "/" },
  { key: "-", code: "Minus", label: "-" },
  { key: "|", code: "Backslash", label: "|" },
  { key: "~", code: "Backquote", label: "~" },
  { key: "Home", code: "Home", label: "Home" },
  { key: "End", code: "End", label: "End" },
  { key: "PageUp", code: "PageUp", label: "PgUp" },
  { key: "PageDown", code: "PageDown", label: "PgDn" },
  { key: "Delete", code: "Delete", label: "Del" },
];
export interface Modifiers {
  ctrl: boolean;
  alt: boolean;
}

/** What a typed character becomes with Ctrl or Alt held, as a terminal sends it. */
export function withModifiers(data: string, { ctrl, alt }: Modifiers): string {
  // More than one character is a paste, a word of the keyboard or an answer of the terminal itself.
  if (Array.from(data).length !== 1) return data;
  let out = data;
  if (ctrl) {
    const code = data.toUpperCase().charCodeAt(0);
    if (data === " ") out = "\0";
    else if (data === "?") out = "\x7f";
    else if (data === "/") out = "\x1f";
    else if (code >= 0x40 && code <= 0x5f) out = String.fromCharCode(code & 0x1f);
  }
  return alt ? `\x1b${out}` : out;
}

const LETTER: Record<string, string> = { ArrowUp: "A", ArrowDown: "B", ArrowRight: "C", ArrowLeft: "D", Home: "H", End: "F" };
const TILDE: Record<string, number> = { Delete: 3, PageUp: 5, PageDown: 6 };
/** `application`: the program asked for the other form of the arrows. */
export function sequence(key: string, mods: Modifiers, application: boolean): string {
  const modifier = 1 + (mods.alt ? 2 : 0) + (mods.ctrl ? 4 : 0);
  if (key in LETTER) return modifier > 1 ? `\x1b[1;${modifier}${LETTER[key]}` : `\x1b${application ? "O" : "["}${LETTER[key]}`;
  if (key in TILDE) return `\x1b[${TILDE[key]}${modifier > 1 ? `;${modifier}` : ""}~`;
  return withModifiers({ Escape: "\x1b", Tab: "\t" }[key] ?? key, mods);
}
