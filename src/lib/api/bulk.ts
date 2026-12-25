/** Rows as text: `key: value`, one per line, `//` turns off and ` // ` at the end has the description. */
import type { ApiParam } from "@/ipc/bindings/ApiParam";

const flat = (text: string) => text.replace(/\\/g, "\\\\").replace(/\n/g, "\\n").replace(/\r/g, "\\r").replace(/(^| )\/\/(?= |$)/g, "$1\\//");
const unflat = (text: string) => text.replace(/\\([\\nr/])/g, (_, c: string) => (c === "n" ? "\n" : c === "r" ? "\r" : c));
/** A colon in the name would end it. */
const key = (text: string) => flat(text).replace(/:/g, "\\:").replace(/^\/\//, "\\//");

export const toBulk = (rows: readonly ApiParam[]): string =>
  rows
    .filter((p) => p.key || p.value)
    .map((p) => `${p.enabled ? "" : "// "}${key(p.key)}: ${flat(p.value)}${p.description ? ` // ${flat(p.description)}` : ""}`)
    .join("\n");

/** What the text does not show comes from the row with the same name, in order. */
export function fromBulk<T extends ApiParam>(text: string, before: readonly T[], make: () => T): T[] {
  const left = [...before];
  return text.split(/\r?\n/).flatMap((raw) => {
    let line = raw.trim();
    if (!line) return [];
    const enabled = !line.startsWith("//");
    if (!enabled) line = line.slice(2).trim();
    if (!line) return [];
    // An address has `//` too, but never with a space on both sides.
    const note = line.lastIndexOf(" // ");
    const description = note < 0 ? "" : unflat(line.slice(note + 4).trim());
    if (note >= 0) line = line.slice(0, note);
    const colon = /(?<!\\)(?:\\\\)*:/.exec(line);
    const at = colon ? colon.index + colon[0].length - 1 : line.length;
    const name = unflat(line.slice(0, at).trim().replace(/\\:/g, ":"));
    const value = unflat(line.slice(at + 1).trim());
    const same = left.findIndex((p) => p.key === name);
    const old = same < 0 ? make() : left.splice(same, 1)[0];
    return [{ ...old, key: name, value, enabled, description }];
  });
}

/** Several lines pasted in a cell: `key: value`, `key=value` or two columns of a sheet. `null` when it is just text. */
export function pastedRows(text: string): { key: string; value: string }[] | null {
  const lines = text.split(/\r?\n/).filter((l) => l.trim());
  if (lines.length < 2) return null;
  const rows = lines.map((l) => /^\s*([^\t:=]+?)\s*(?:\t|:|=)\s*(.*?)\s*$/.exec(l));
  return rows.every((r) => r) ? rows.map((r) => ({ key: r![1], value: r![2] })) : null;
}
