import type { NoteMatch } from "@/ipc/bindings/NoteMatch";

const BEFORE = 40;
const LENGTH = 220;
/** The part of the line around the first match, split in plain and highlighted pieces. */
export function pieces(m: NoteMatch): { text: string; hit: boolean }[] {
  const from = Math.max(0, (m.ranges.at(0)?.[0] ?? 0) - BEFORE);
  const to = Math.min(m.text.length, from + LENGTH);
  const out: { text: string; hit: boolean }[] = [];
  let at = from;
  const add = (end: number, hit: boolean) => {
    if (end > at) out.push({ text: m.text.slice(at, end), hit });
    at = Math.max(at, end);
  };
  for (const [a, b] of m.ranges) {
    if (a >= to) break;
    add(Math.min(a, to), false);
    add(Math.min(b, to), true);
  }
  add(to, false);
  if (from > 0) out.unshift({ text: "…", hit: false });
  if (to < m.text.length) out.push({ text: "…", hit: false });
  return out;
}
