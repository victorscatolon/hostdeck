/** Line diff (Myers) and three-way merge of note texts. */

/** Lines `start..end` of the old text become `lines`. */
export interface Edit {
  start: number;
  end: number;
  lines: string[];
}
/** Above this many differences the exact path costs too much memory: the whole middle counts as changed. */
const MAX_STEPS = 2000;

export function diffLines(a: readonly string[], b: readonly string[]): Edit[] {
  let head = 0;
  while (head < a.length && head < b.length && a[head] === b[head]) head++;
  let tail = 0;
  while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++;
  const n = a.length - head - tail;
  const m = b.length - head - tail;
  if (!n && !m) return [];
  const whole = [{ start: head, end: head + n, lines: b.slice(head, head + m) }];
  if (!n || !m) return whole;

  const offset = n + m + 1;
  const reach = new Int32Array(2 * offset + 1);
  const trace: Int32Array[] = [];
  let steps = -1;
  search: for (let d = 0; d <= Math.min(n + m, MAX_STEPS); d++) {
    // Only the diagonals reached so far matter when walking back.
    trace.push(reach.slice(offset - d - 1, offset + d + 2));
    for (let k = -d; k <= d; k += 2) {
      let x = k === -d || (k !== d && reach[offset + k - 1] < reach[offset + k + 1]) ? reach[offset + k + 1] : reach[offset + k - 1] + 1;
      let y = x - k;
      while (x < n && y < m && a[head + x] === b[head + y]) {
        x++;
        y++;
      }
      reach[offset + k] = x;
      if (x >= n && y >= m) {
        steps = d;
        break search;
      }
    }
  }
  if (steps < 0) return whole;

  /** `at`: where the edit starts in the new text. */
  const edits: (Edit & { at: number })[] = [];
  let x = n;
  let y = m;
  for (let d = steps; d > 0; d--) {
    const row = trace[d];
    const at = (k: number) => row[k + d + 1];
    const k = x - y;
    const down = k === -d || (k !== d && at(k - 1) < at(k + 1));
    const px = down ? at(k + 1) : at(k - 1);
    const py = px - (down ? k + 1 : k - 1);
    const last = edits.at(-1);
    // Where this step ends, before the equal lines that follow it.
    const ex = down ? px : px + 1;
    const ey = down ? py + 1 : py;
    const added = down ? [b[head + py]] : [];
    if (last && last.start === head + ex && last.at === head + ey) {
      last.start = head + px;
      last.at = head + py;
      last.lines.unshift(...added);
    } else edits.push({ start: head + px, end: head + ex, lines: added, at: head + py });
    x = px;
    y = py;
  }
  return edits.reverse().map(({ start, end, lines }) => ({ start, end, lines }));
}

const overlap = (a: Edit, b: Edit) => (a.start < b.end && b.start < a.end) || (a.start === b.start && a.end === a.start && b.end === b.start);
const same = (a: Edit, b: Edit) => a.start === b.start && a.end === b.end && a.lines.length === b.lines.length && a.lines.every((l, i) => l === b.lines[i]);
const before = (a: Edit, b: Edit) => a.start - b.start || a.end - b.end;

/** `null` when both sides changed the same lines in different ways. */
export function merge3(base: string, mine: string, theirs: string): string | null {
  if (mine === theirs || theirs === base) return mine;
  if (mine === base) return theirs;
  const lines = base.split("\n");
  const ours = diffLines(lines, mine.split("\n"));
  const others = diffLines(lines, theirs.split("\n"));
  const out: string[] = [];
  let at = 0;
  let i = 0;
  let j = 0;
  while (i < ours.length || j < others.length) {
    const a: Edit | undefined = ours[i];
    const b: Edit | undefined = others[j];
    let next = a ?? b;
    if (a && b) {
      if (same(a, b)) j++;
      else if (overlap(a, b)) return null;
      else if (before(b, a) < 0) next = b;
    }
    if (next === a) i++;
    else j++;
    out.push(...lines.slice(at, next.start), ...next.lines);
    at = next.end;
  }
  return [...out, ...lines.slice(at)].join("\n");
}
