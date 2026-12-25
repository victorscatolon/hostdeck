/** Ties an xterm to a core session: typing order, backpressure and closing. */
import type { OpenedTerminal } from "@/ipc/bindings/OpenedTerminal";
import type { TerminalEvent } from "@/ipc/bindings/TerminalEvent";
import type { TerminalSize } from "@/ipc/bindings/TerminalSize";
import * as ipc from "@/ipc/commands";

/** Groups acknowledgements: one per large block, or after a brief pause. */
const ACK_BYTES = 128 * 1024;
const ACK_DELAY = 40;

export interface Sink {
  /** Comes before any output. */
  opened: (terminal: OpenedTerminal) => void;
  write: (data: Uint8Array, drawn: () => void) => void;
  event: (event: TerminalEvent) => void;
  failed: (error: unknown) => void;
}

export class TerminalSession {
  #id: string | null = null;
  #closed = false;
  #unacked = 0;
  #ackTimer: ReturnType<typeof setTimeout> | undefined;
  #input = "";
  #queue: ((id: string) => Promise<void>)[] = [];
  #sending = false;
  #size: TerminalSize;
  readonly #sink: Sink;

  constructor(sink: Sink, size: TerminalSize) {
    this.#sink = sink;
    this.#size = size;
  }

  async open(source: ipc.TerminalSource): Promise<void> {
    const opened = { ...this.#size };
    // The first output may arrive before the answer that says how to read it.
    let early: (ArrayBuffer | TerminalEvent)[] | null = [];
    const receive = (message: ArrayBuffer | TerminalEvent) => {
      if (this.#closed) return;
      if (message instanceof ArrayBuffer) {
        const bytes = new Uint8Array(message);
        this.#sink.write(bytes, () => this.#drawn(bytes.byteLength));
      } else this.#sink.event(message);
    };
    const terminal = await ipc.terminalOpen(source, opened, (message) => {
      if (early) early.push(message);
      else receive(message);
    });
    // The tab may have been closed while the connection was opening.
    if (this.#closed) return ipc.terminalClose(terminal.id);
    this.#id = terminal.id;
    this.#sink.opened(terminal);
    const waiting = early;
    early = null;
    waiting.forEach(receive);
    this.#flushAck();
    void this.#pump();
    if (opened.cols !== this.#size.cols || opened.rows !== this.#size.rows) this.resize(this.#size);
  }

  get id() {
    return this.#id;
  }

  #drawn(bytes: number) {
    this.#unacked += bytes;
    if (this.#unacked >= ACK_BYTES) this.#flushAck();
    else this.#ackTimer ??= setTimeout(() => this.#flushAck(), ACK_DELAY);
  }
  #flushAck() {
    clearTimeout(this.#ackTimer);
    this.#ackTimer = undefined;
    if (!this.#id || !this.#unacked || this.#closed) return;
    const bytes = this.#unacked;
    this.#unacked = 0;
    void ipc.terminalAck(this.#id, bytes).catch(() => undefined);
  }

  /** One send at a time: concurrent async commands could arrive out of order. */
  write(data: string) {
    this.#input += data;
    void this.#pump();
  }
  /** Something the core writes by itself, after what was already typed. Its failure does not end the session. */
  deliver(send: (id: string) => Promise<void>): Promise<void> {
    return new Promise((resolve, reject) => {
      this.#queue.push((id) => send(id).then(resolve, reject));
      void this.#pump();
    });
  }
  async #pump() {
    if (this.#sending || !this.#id || this.#closed) return;
    this.#sending = true;
    try {
      while ((this.#input || this.#queue.length) && !this.#closed) {
        const data = this.#input;
        this.#input = "";
        if (data) await ipc.terminalWrite(this.#id, data);
        await this.#queue.shift()?.(this.#id);
      }
    } catch (e) {
      this.#input = "";
      if (!this.#closed) this.#sink.failed(e);
    } finally {
      this.#sending = false;
    }
  }

  resize(size: TerminalSize) {
    this.#size = size;
    if (this.#id && !this.#closed) void ipc.terminalResize(this.#id, size).catch(() => undefined);
  }

  close() {
    if (this.#closed) return;
    this.#closed = true;
    clearTimeout(this.#ackTimer);
    if (this.#id) void ipc.terminalClose(this.#id).catch(() => undefined);
  }
}
