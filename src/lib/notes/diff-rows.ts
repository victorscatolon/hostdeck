import { diffLines } from "./merge";

export interface DiffSide {
  /** Line number, from 1. */
  no: number;
  text: string;
}
/** `skip` stands for equal lines left out. In `change`, a missing side is an added or removed line. */
export type DiffRow = { kind: "same" | "change"; old: DiffSide | null; now: DiffSide | null } | { kind: "skip"; count: number };

/** Lines paired for the side by side view, with `context` equal lines around each change. */
export function diffRows(old: string, now: string, context = 3): DiffRow[] {
  const a = old.replace(/\r\n/g, "\n").split("\n");
  const b = now.replace(/\r\n/g, "\n").split("\n");
  const edits = diffLines(a, b);
  if (!edits.length) return [];
  const rows: DiffRow[] = [];
  let i = 0;
  let j = 0;
  const same = (end: number, last: boolean) => {
    const from = i;
    const head = rows.length ? context : 0;
    const tail = last ? 0 : context;
    const hidden = end - from - head - tail;
    while (i < end) {
      if (hidden > 1 && i === from + head) {
        rows.push({ kind: "skip", count: hidden });
        i += hidden;
        j += hidden;
        continue;
      }
      rows.push({ kind: "same", old: { no: i + 1, text: a[i] }, now: { no: j + 1, text: b[j] } });
      i++;
      j++;
    }
  };
  for (const e of edits) {
    same(e.start, false);
    const removed = e.end - e.start;
    for (let k = 0; k < Math.max(removed, e.lines.length); k++) {
      rows.push({
        kind: "change",
        old: k < removed ? { no: i + k + 1, text: a[i + k] } : null,
        now: k < e.lines.length ? { no: j + k + 1, text: e.lines[k] } : null,
      });
    }
    i += removed;
    j += e.lines.length;
  }
  same(a.length, true);
  return rows;
}

/** In a single column, the removed lines of a block come before the added ones. */
export function unifiedRows(rows: DiffRow[]): DiffRow[] {
  const out: DiffRow[] = [];
  let added: DiffRow[] = [];
  const flush = () => {
    out.push(...added);
    added = [];
  };
  for (const r of rows) {
    if (r.kind !== "change") {
      flush();
      out.push(r);
      continue;
    }
    if (r.old) out.push({ ...r, now: null });
    if (r.now) added.push({ ...r, old: null });
  }
  flush();
  return out;
}
