import { mergeProperties, splitProperties } from "./templates";

/** Where the text starts, after the properties or the mark of a UTF-8 file. */
const startOf = (text: string) => text.length - splitProperties(text).content.length || Number(text.startsWith("\uFEFF"));

/**
 * Inserting a template at `at`: `head` replaces the start of the note up to `headEnd`, and `content`
 * goes at `from`, which is never inside the properties.
 */
export function templateEdit(note: string, template: string, at: number): { head: string; headEnd: number; content: string; from: number } {
  const merged = mergeProperties(note, template);
  const headEnd = startOf(note);
  const head = merged.slice(0, startOf(merged));
  return { head: head.length > 1 && !head.endsWith("\n") ? `${head}\n` : head, headEnd, content: splitProperties(template).content, from: Math.max(at, headEnd) };
}
