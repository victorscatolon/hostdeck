import { frontmatterRange, parseNote } from "./markdown/grammar";
import { headingsOf, normalizeEol } from "./markdown/scan";

export interface OutlineItem {
  level: number;
  text: string;
  /** Starts at 1; pass it to `reveal` of the pane hooks. */
  line: number;
}

/**
 * Headings of a note. Below a size it reads the whole tree; above it only the lines that look like
 * headings, outside code and properties, because it is called while typing.
 */
export function outlineOf(body: string): OutlineItem[] {
  const text = normalizeEol(body);
  if (text.length < 200_000) return headingsOf(parseNote(text), text).map(({ level, text: title, line }) => ({ level, text: title, line }));
  const out: OutlineItem[] = [];
  const skip = frontmatterRange(text);
  let fence = "";
  let line = 0;
  for (let at = 0; at <= text.length; ) {
    const nl = text.indexOf("\n", at);
    const end = nl < 0 ? text.length : nl;
    line++;
    const start = text.charCodeAt(at);
    // `#`, backtick, `~` or a space: anything else cannot start a heading or a fence.
    if (at > skip && (start === 35 || start === 96 || start === 126 || start === 32)) {
      const raw = text.slice(at, end);
      const mark = /^ {0,3}(`{3,}|~{3,})(.*)$/.exec(raw);
      if (mark && !fence) fence = mark[1];
      else if (mark && mark[1].startsWith(fence) && !mark[2].trim()) fence = "";
      else if (!fence && /^ {0,3}#{1,6}(\s|$)/.test(raw)) for (const h of headingsOf(parseNote(raw), raw)) out.push({ level: h.level, text: h.text, line });
    }
    if (nl < 0) break;
    at = nl + 1;
  }
  return out;
}
