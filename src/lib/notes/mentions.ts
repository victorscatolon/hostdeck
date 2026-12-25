import type { NoteMatch } from "@/ipc/bindings/NoteMatch";

/** Turns the first mention of the line into a link. `null` if the note no longer has that line. */
export function linkMention(body: string, match: NoteMatch, target: string): string | null {
  const range = match.ranges.at(0);
  if (!range) return null;
  const lines = body.split("\n");
  const line = lines.at(match.line - 1);
  // The match may bring the line without the spaces at its ends.
  const shift = line?.indexOf(match.text) ?? -1;
  if (line === undefined || shift < 0 || match.line < 1) return null;
  const [from, to] = [range[0] + shift, range[1] + shift];
  const text = line.slice(from, to);
  // Inside a table the bar would start another cell.
  const bar = line.trimStart().startsWith("|") ? "\\|" : "|";
  const link = text === target ? `[[${target}]]` : `[[${target}${bar}${text}]]`;
  lines[match.line - 1] = line.slice(0, from) + link + line.slice(to);
  return lines.join("\n");
}
