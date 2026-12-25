import type { ApiConversionNote } from "@/ipc/bindings/ApiConversionNote";
import type { ApiNoteCode } from "@/ipc/bindings/ApiNoteCode";

export interface NoteGroup {
  code: ApiNoteCode;
  level: ApiConversionNote["level"];
  items: ApiConversionNote[];
}
const ORDER = { skipped: 0, lossy: 1, info: 2 };
/** One entry per reason, what was left out first. */
export function groupNotes(notes: readonly ApiConversionNote[]): NoteGroup[] {
  const map = new Map<ApiNoteCode, NoteGroup>();
  for (const note of notes) {
    const known = map.get(note.code);
    if (!known) map.set(note.code, { code: note.code, level: note.level, items: [note] });
    else {
      known.items.push(note);
      if (ORDER[note.level] < ORDER[known.level]) known.level = note.level;
    }
  }
  return [...map.values()].sort((a, b) => ORDER[a.level] - ORDER[b.level] || b.items.length - a.items.length);
}
