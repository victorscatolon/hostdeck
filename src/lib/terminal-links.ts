/** Files named in the output of a terminal, with the line when there is one. */

export interface FileMention {
  path: string;
  line?: number;
  /** Position in the text. */
  start: number;
  end: number;
}

// file.ts:10:5, file.cs(10,5), src/file.ts, C:\x\file.rs:10
const PLAIN = /((?:[a-zA-Z]:)?[^\s:"'`()<>|*?[\]{},;=]*[^\s:"'`()<>|*?[\]{},;=.]\.[a-zA-Z][\w]{0,9})(?::(\d+)(?::\d+)?|\((\d+)(?:,\d+)?\))?/g;
// Python: File "x y.py", line 10. Also any other quoted path.
const QUOTED = /"([^"\n]+\.[a-zA-Z]\w{0,9})"(?:, line (\d+))?/g;
const MAX_MENTIONS = 12;

export function fileMentions(text: string): FileMention[] {
  const found: FileMention[] = [];
  for (const [pattern, quoted] of [[QUOTED, true], [PLAIN, false]] as const) {
    for (const m of text.matchAll(pattern)) {
      const start = m.index + (quoted ? 1 : 0);
      const end = quoted ? start + m[1].length : m.index + m[0].length;
      // An address is a link of its own, and the quoted form wins over its pieces.
      if (/[a-z]:\/\/\S*$/i.test(text.slice(0, start + 8).split(/\s/).at(-1) ?? "")) continue;
      if (found.some((f) => start < f.end && end > f.start)) continue;
      const line = Number(m[2] ?? m[3]);
      found.push({ path: m[1], ...(line > 0 && { line }), start, end });
      if (found.length >= MAX_MENTIONS) return found;
    }
  }
  return found.sort((a, b) => a.start - b.start);
}
