/** Lines of a container on screen. The text comes from the container, so nothing in it is trusted. */
import type { ContainerLogLine } from "@/ipc/bindings/ContainerLogLine";

/** Lines asked for when opening, and again when the container comes back. */
export const TAIL = 500;
export const MAX_LINES = 10_000;
/** Drawn as one block, which the browser skips while it is out of sight. */
export const CHUNK = 200;
const MAX_TEXT = 16_000;

export interface LogRow {
  id: number;
  /** `gap`: there may be lines missing here. */
  kind: "stdout" | "stderr" | "gap";
  time: number | null;
  text: string;
}
/** Never changes: a block that grows is replaced, so the others are not drawn again. */
export interface LogChunk {
  id: number;
  rows: readonly LogRow[];
}

// Colours, movements and titles, also when the end is missing.
// eslint-disable-next-line no-control-regex
const SEQUENCE = /\x1b(?:\[[0-?]*[ -/]*(?:[@-~]|$)|[\]PX^_][^\x07\x1b]*(?:\x07|\x1b\\|$)|[ -/]*[0-~]?)|\x9b[0-?]*[ -/]*(?:[@-~]|$)/g;
// Other control characters, and the marks that change the direction of the text.
// eslint-disable-next-line no-control-regex
const CONTROL = /[\x00-\x08\x0b-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]/g;
export function cleanLine(text: string): string {
  const cut = text.length > MAX_TEXT ? `${text.slice(0, MAX_TEXT)}…` : text;
  const plain = cut.replace(SEQUENCE, "");
  // A progress bar writes over itself: what stays is the last thing written.
  const shown = plain.includes("\r") ? (plain.split("\r").findLast((part) => part.trim()) ?? "") : plain;
  return shown.replace(CONTROL, "");
}

const keyOf = (l: ContainerLogLine) => `${l.stream}\0${l.text}`;
const count = (map: Map<string, number>, key: string, by: 1 | -1) => map.set(key, (map.get(key) ?? 0) + by);

/**
 * Bounded list of lines. Following again starts with lines that are already here; `resume` has to come before them, so that
 * they are not repeated.
 */
export class LogBuffer {
  chunks: readonly LogChunk[] = [];
  size = 0;
  /** How many have ever arrived, to say how many are new while paused. */
  received = 0;
  #next = 0;
  /** Last moment received, and the lines of that moment. */
  #last: number | null = null;
  #atLast = new Map<string, number>();
  /** The same without a time, for an engine that does not tell it. */
  #untimed: string[] = [];
  #replay: { until: number | null; seen: Map<string, number>; checked: boolean } | null = null;

  resume() {
    if (!this.received) return;
    const seen = new Map(this.#last === null ? [] : this.#atLast);
    if (this.#last === null) for (const key of this.#untimed) count(seen, key, 1);
    this.#replay = { until: this.#last, seen, checked: false };
  }
  #repeated(line: ContainerLogLine): boolean {
    const replay = this.#replay;
    if (!replay) return false;
    if (line.time !== null && replay.until !== null && line.time !== replay.until) return line.time < replay.until;
    const key = keyOf(line);
    if ((replay.seen.get(key) ?? 0) < 1) return false;
    count(replay.seen, key, -1);
    return true;
  }
  #remember(line: ContainerLogLine) {
    if (line.time === null) {
      this.#untimed.push(keyOf(line));
      if (this.#untimed.length > TAIL * 2) this.#untimed = this.#untimed.slice(-TAIL);
    } else if (this.#last === null || line.time > this.#last) {
      this.#last = line.time;
      this.#atLast = new Map([[keyOf(line), 1]]);
    } else if (line.time === this.#last) count(this.#atLast, keyOf(line), 1);
  }

  push(lines: readonly ContainerLogLine[]) {
    const rows: LogRow[] = [];
    for (const line of lines) {
      const repeated = this.#repeated(line);
      if (this.#replay && !this.#replay.checked) {
        this.#replay.checked = true;
        // The oldest line received again is already new: what came between them was not received.
        if (!repeated && this.size) rows.push({ id: this.#next++, kind: "gap", time: null, text: "" });
      }
      if (repeated) continue;
      this.#remember(line);
      this.received++;
      rows.push({ id: this.#next++, kind: line.stream, time: line.time, text: cleanLine(line.text) });
    }
    if (rows.length) this.#append(rows.length > MAX_LINES ? rows.slice(-MAX_LINES) : rows);
  }
  #append(rows: LogRow[]) {
    const chunks = [...this.chunks];
    let at = 0;
    const open = chunks.at(-1);
    if (open && open.rows.length < CHUNK) {
      at = CHUNK - open.rows.length;
      chunks[chunks.length - 1] = { id: open.id, rows: [...open.rows, ...rows.slice(0, at)] };
    }
    for (; at < rows.length; at += CHUNK) chunks.push({ id: rows[at].id, rows: rows.slice(at, at + CHUNK) });
    this.size += rows.length;
    while (this.size - chunks[0].rows.length >= MAX_LINES) this.size -= chunks.shift()!.rows.length;
    this.chunks = chunks;
  }
  /** Only the screen: the lines do not come back when following again. */
  clear() {
    this.chunks = [];
    this.size = 0;
  }
}

/** The parts of a text, with the ones that match at the odd positions. */
export function splitMatches(text: string, query: string): string[] {
  if (!query) return [text];
  const pattern = new RegExp(`(${query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")})`, "gi");
  return text.split(pattern);
}
export function matchingRows(chunks: readonly LogChunk[], query: string): number[] {
  if (!query) return [];
  const pattern = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "i");
  return chunks.flatMap((c) => c.rows.flatMap((r) => (pattern.test(r.text) ? [r.id] : [])));
}
export const logText = (chunks: readonly LogChunk[], times: boolean) =>
  chunks
    .flatMap((c) => c.rows)
    .filter((r) => r.kind !== "gap")
    .map((r) => (times && r.time !== null ? `${new Date(r.time).toISOString()} ${r.text}` : r.text))
    .join("\n");
