/**
 * Finds out which commands were sent in a terminal, for the history.
 *
 * It reads what the shell printed after the prompt instead of what was typed: completion, history recall and editing come out
 * right, and what is not echoed, such as a password, is never seen.
 */
import type { IBuffer, IDisposable, IMarker, Terminal } from "@xterm/xterm";

/** Answers xterm gives by itself: cursor position, device attributes, focus and colours. */
// eslint-disable-next-line no-control-regex
const REPLY = /^\x1b(?:\[[?>]?[\d;]*[Rcn]|\[[IO]|\[\?[\d;]*\$y|\][^\x07]*|P[^\x1b]*)/;
// eslint-disable-next-line no-control-regex
const PASTE = /\x1b\[200~([\s\S]*?)\x1b\[201~/g;
/** Ctrl+C, Ctrl+D and Ctrl+Z abandon the line. */
// eslint-disable-next-line no-control-regex
const ABORT = /[\x03\x04\x1a]/;

export const isReply = (data: string) => REPLY.test(data);

export class CommandTracker {
  readonly #term: Terminal;
  readonly #found: (command: string) => void;
  readonly #lineFeed: IDisposable;
  #prompt = "";
  /** Row and column where typing began. */
  #start: { marker: IMarker; column: number } | null = null;
  #multiline = false;
  #hidden = false;
  #sent: { start: { marker: IMarker; column: number }; end: IMarker; multiline: boolean } | null = null;

  constructor(term: Terminal, found: (command: string) => void) {
    this.#term = term;
    this.#found = found;
    this.#lineFeed = term.onLineFeed(() => this.#read());
  }

  /** Everything xterm sends to the shell goes through here. */
  input(data: string) {
    if (isReply(data)) return;
    if (this.#term.buffer.active.type === "alternate") return this.reset();
    const typed = data.replace(PASTE, (_, text: string) => {
      this.#multiline ||= /[\r\n]/.test(text.trimEnd());
      return " ";
    });
    if (ABORT.test(typed)) return this.reset();
    if (!this.#start) this.#begin();
    const enter = typed.indexOf("\r");
    if (enter < 0) return;
    // Several commands at once without bracketed paste: their echoes mix with the output.
    const single = enter === typed.length - 1;
    const start = this.#start;
    const end = this.#term.registerMarker(0);
    this.#start = null;
    const hidden = this.#hidden;
    this.#hidden = false;
    if (single && start && !hidden) this.#sent = { start, end, multiline: this.#multiline };
    this.#multiline = false;
  }

  /** The line being typed got a secret: it stays out of the history. */
  hide() {
    this.#hidden = true;
  }
  /** Forgets the line being typed. */
  reset() {
    this.#hidden = false;
    this.#start = null;
    this.#sent = null;
    this.#multiline = false;
  }
  dispose() {
    this.#lineFeed.dispose();
  }

  #begin() {
    const buffer = this.#term.buffer.active;
    const row = buffer.baseY + buffer.cursorY;
    const first = firstRow(buffer, row);
    const column = (row - first) * this.#term.cols + buffer.cursorX;
    const prompt = logicalLine(buffer, first).slice(0, column);
    // At column 0 there is no prompt yet: the previous command is still running or reads its input.
    if (prompt.trim()) this.#prompt = prompt;
    this.#start = { marker: this.#term.registerMarker(0), column };
  }

  #read() {
    const sent = this.#sent;
    if (!sent) return;
    this.#sent = null;
    if (sent.end.line < 0) return;
    const buffer = this.#term.buffer.active;
    const last = firstRow(buffer, sent.end.line);
    // The prompt may have moved while typing (Ctrl+L, completion lists): only a pasted block spans from where it began.
    const first = sent.multiline && sent.start.marker.line >= 0 ? Math.min(last, firstRow(buffer, sent.start.marker.line)) : last;
    const lines: string[] = [];
    for (let row = first; row <= last; row++) if (row === first || !buffer.getLine(row)?.isWrapped) lines.push(this.#clean(buffer, row));
    const column = this.#prompt && lines[0].startsWith(this.#prompt.trimEnd()) ? this.#prompt.length : sent.start.column;
    if (!column) return;
    const command = [lines[0].slice(column), ...lines.slice(1)].join("\n").trimEnd();
    // A leading space keeps a command out of the history, as in bash.
    if (command.trim() && !/^\s/.test(command)) this.#found(command);
  }

  #clean(buffer: IBuffer, row: number) {
    const text = logicalLine(buffer, row).trimEnd();
    // Prompt on the right-hand side (zsh, fish).
    return text.length >= this.#term.cols - 2 && !buffer.getLine(row + 1)?.isWrapped ? text.replace(/ {3,}\S.*$/, "") : text;
  }
}

function firstRow(buffer: IBuffer, row: number) {
  let first = row;
  while (first > 0 && buffer.getLine(first)?.isWrapped) first--;
  return first;
}
/** A line with the rows it wrapped into. */
function logicalLine(buffer: IBuffer, first: number) {
  let text = buffer.getLine(first)?.translateToString(false) ?? "";
  for (let row = first + 1; buffer.getLine(row)?.isWrapped; row++) text += buffer.getLine(row)!.translateToString(false);
  return text;
}
