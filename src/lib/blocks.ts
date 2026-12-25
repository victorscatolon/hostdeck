/**
 * Divides the output of a terminal into blocks, one per command.
 *
 * The shells opened by Hostdeck send `OSC 633 ; <mark> ; <kind> ; <data>`, where `mark` is a random value that only this
 * terminal knows: output that imitates the marks is ignored. `OSC 633` is the one Windows keeps in order with the text around
 * it. Other shells may send the common `OSC 133`, which anyone can write, so `trusted` is false for them.
 */
import type { IBuffer, IDisposable, IMarker, Terminal } from "@xterm/xterm";

export interface Block {
  id: number;
  command: string;
  startedAt: number;
  finishedAt: number | null;
  exitCode: number | null;
  bookmarked: boolean;
  /** First row of the prompt, first row of the output and the row after the last. */
  start: IMarker;
  output: IMarker;
  end: IMarker | null;
}
/** Absolute rows of the buffer. */
export interface Span {
  top: number;
  output: number;
  bottom: number;
}
interface Events {
  /** The list or a block changed. */
  changed: () => void;
  finished: (block: Block) => void;
  cwd: (dir: string) => void;
  /** The shell started or stopped waiting for a command. */
  ready: (ready: boolean) => void;
}

const MAX_BLOCKS = 1000;
let nextId = 1;

/** Undoes the escapes of the scripts in `crates/ssh/src/shells`. */
const unescape = (text: string) => text.replace(/\\([\\n])/g, (_, c: string) => (c === "n" ? "\n" : "\\"));

export class BlockTracker {
  readonly #term: Terminal;
  readonly #events: Events;
  readonly #handlers: IDisposable[];
  #mark: string | null = null;
  #prompt: { start: IMarker; input: { marker: IMarker; column: number } | null } | null = null;
  #running: Block | null = null;
  #blocks: Block[] = [];

  constructor(term: Terminal, events: Events) {
    this.#term = term;
    this.#events = events;
    this.#handlers = [
      term.parser.registerOscHandler(633, (data) => this.#own(data)),
      term.parser.registerOscHandler(133, (data) => this.#common(data)),
      term.parser.registerOscHandler(7, (data) => this.#folder(data)),
      term.parser.registerCsiHandler({ final: "J" }, (params) => this.#erased(params[0])),
    ];
  }

  get trusted() {
    return this.#mark !== null;
  }
  get blocks(): readonly Block[] {
    return this.#blocks;
  }
  get running() {
    return this.#running;
  }

  /** A new shell in the same terminal. Without a mark, the common sequences are accepted. */
  attach(mark: string | null) {
    this.#mark = mark;
    this.#prompt = null;
    this.#running = null;
    this.#events.ready(false);
    this.#events.changed();
  }
  dispose() {
    for (const h of this.#handlers) h.dispose();
  }

  span(block: Block): Span {
    const buffer = this.#term.buffer.normal;
    // A disposed marker belongs to a row that already left the scrollback.
    const row = (m: IMarker) => Math.max(0, m.line);
    const bottom = block.end ? row(block.end) : buffer.baseY + buffer.cursorY + 1;
    const output = Math.min(row(block.output), bottom);
    return { top: Math.min(row(block.start), output), output, bottom };
  }
  at(row: number): Block | null {
    return this.#blocks.findLast((b) => {
      const s = this.span(b);
      return row >= s.top && row < s.bottom;
    }) ?? null;
  }
  /** Lines of the output, without the breaks added by the width of the terminal. */
  lines(block: Block): { text: string; row: number }[] {
    const buffer = this.#term.buffer.normal;
    const { output, bottom } = this.span(block);
    const lines: { text: string; row: number }[] = [];
    for (let row = output; row < bottom; row++) {
      const line = buffer.getLine(row);
      if (!line) break;
      const text = line.translateToString(!buffer.getLine(row + 1)?.isWrapped);
      if (line.isWrapped && lines.length) lines[lines.length - 1].text += text;
      else lines.push({ text, row });
    }
    while (lines.length && !lines[lines.length - 1].text.trim()) lines.pop();
    return lines;
  }
  text(block: Block) {
    return this.lines(block)
      .map((l) => l.text.trimEnd())
      .join("\n");
  }
  toggleBookmark(block: Block) {
    block.bookmarked = !block.bookmarked;
    this.#events.changed();
  }

  #own(data: string): boolean {
    const [mark, kind, ...rest] = data.split(";");
    if (!this.#mark || mark !== this.#mark) return true;
    const value = rest.join(";");
    if (kind === "cwd") this.#events.cwd(value);
    else this.#step(kind, value ? unescape(value) : "");
    return true;
  }
  #common(data: string): boolean {
    if (this.trusted) return true;
    const [kind, ...rest] = data.split(";");
    this.#step(kind, kind === "D" ? (rest[0] ?? "") : "");
    return true;
  }
  #folder(data: string): boolean {
    if (this.trusted) return true;
    try {
      const { protocol, pathname } = new URL(data);
      if (protocol === "file:") this.#events.cwd(decodeURIComponent(pathname));
    } catch {
      // Not an address: nothing to show.
    }
    return true;
  }

  #step(kind: string, value: string) {
    const active = this.#term.buffer.active;
    // A full-screen program that prints prompts, such as tmux, has rows of its own.
    if (active.type === "alternate") return;
    if (kind === "A") {
      // Enter alone: the previous prompt had no command.
      this.#prompt?.start.dispose();
      this.#prompt = { start: this.#term.registerMarker(0), input: null };
    } else if (kind === "B") {
      // The line editor may write the prompt again: the last one counts.
      this.#prompt ??= { start: this.#term.registerMarker(0), input: null };
      this.#prompt.input?.marker.dispose();
      this.#prompt.input = { marker: this.#term.registerMarker(0), column: active.cursorX };
      if (!this.#running) this.#events.ready(true);
    } else if (kind === "C") this.#begin(value);
    else if (kind === "D") this.#finish(value);
  }

  #begin(command: string) {
    const prompt = this.#prompt;
    this.#prompt = null;
    if (!prompt || this.#running) return;
    const output = this.#term.registerMarker(0);
    this.#running = {
      id: nextId++,
      command: command || this.#typed(prompt.input),
      startedAt: Date.now(),
      finishedAt: null,
      exitCode: null,
      bookmarked: false,
      start: prompt.start,
      output,
      end: null,
    };
    this.#blocks = [...this.#alive(), this.#running].slice(-MAX_BLOCKS);
    this.#events.ready(false);
    this.#events.changed();
  }

  #finish(code: string) {
    const block = this.#running;
    if (!block) return;
    this.#running = null;
    // Output without a final line break shares its last row with the next prompt.
    block.end = this.#term.registerMarker(this.#term.buffer.active.cursorX ? 1 : 0);
    block.finishedAt = Date.now();
    block.exitCode = /^-?\d+$/.test(code) ? Number(code) : null;
    this.#events.finished(block);
    this.#events.changed();
  }

  /** The command as the shell shows it, for the shells that do not send it. */
  #typed(input: { marker: IMarker; column: number } | null) {
    if (!input || input.marker.line < 0) return "";
    const buffer = this.#term.buffer.active;
    const last = buffer.baseY + buffer.cursorY;
    let text = "";
    for (let row = input.marker.line; row < last || row === input.marker.line; row++) {
      const line = buffer.getLine(row);
      if (!line) break;
      const part = line.translateToString(!buffer.getLine(row + 1)?.isWrapped, row === input.marker.line ? input.column : 0);
      if (row === input.marker.line || line.isWrapped) text += part;
      // Prompt of the following lines in bash.
      else text += `\n${part.replace(/^> /, "")}`;
    }
    return text.trim();
  }

  #alive() {
    return this.#blocks.filter((b) => !b.end || b.end.line >= 0);
  }

  /** `clear` and `cls` erase rows without removing them. */
  #erased(what: number | number[]): boolean {
    const buffer: IBuffer = this.#term.buffer.active;
    if ((what === 2 || what === 3) && buffer.type === "normal" && this.#blocks.length) {
      const kept = this.#blocks.filter((b) => (what === 2 ? this.span(b).bottom <= buffer.baseY : this.span(b).top >= buffer.baseY));
      if (kept.length < this.#blocks.length) {
        this.#blocks = kept;
        this.#events.changed();
      }
    }
    // Only listening: xterm still does the erasing.
    return false;
  }
}

/** "850 ms", "2.3 s", "4 min 10 s", "1 h 5 min". */
export function formatDuration(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)} ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(ms < 10_000 ? 1 : 0)} s`;
  const minutes = Math.floor(ms / 60_000);
  if (minutes < 60) return `${minutes} min ${Math.floor((ms % 60_000) / 1000)} s`;
  return `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}
