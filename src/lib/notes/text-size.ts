export const NOTE_SIZE = { min: 10, max: 32, standard: 14 } as const;

export const clampNoteSize = (px: number) => Math.min(NOTE_SIZE.max, Math.max(NOTE_SIZE.min, px));
/** The font of the app comes after the chosen one, which may not be installed. */
export const noteFont = (family: string) => {
  const name = family.replace(/["\\;{}]/g, "").trim();
  return name ? `"${name}", var(--font-sans)` : "var(--font-sans)";
};
/** Size after a key pressed with Ctrl or Cmd, as in a browser; `null` when the key means something else. */
export function noteSizeFor(key: string, size: number): number | null {
  if (key === "=" || key === "+") return clampNoteSize(size + 1);
  if (key === "-") return clampNoteSize(size - 1);
  return key === "0" ? NOTE_SIZE.standard : null;
}
