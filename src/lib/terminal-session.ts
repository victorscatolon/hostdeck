/** Liga um xterm a uma sessão do núcleo: ordem da digitação, backpressure e encerramento. */
import type { TerminalEvent } from "@/ipc/bindings/TerminalEvent";
import type { TerminalSize } from "@/ipc/bindings/TerminalSize";
import * as ipc from "@/ipc/commands";

/** Agrupa confirmações: uma por bloco grande, ou depois de uma breve pausa. */
const ACK_BYTES = 128 * 1024;
const ACK_DELAY = 40;

export interface Sink {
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
  #sending = false;
  #size: TerminalSize;
  readonly #sink: Sink;

  constructor(sink: Sink, size: TerminalSize) {
    this.#sink = sink;
    this.#size = size;
  }

  async open(source: ipc.TerminalSource): Promise<void> {
    const opened = { ...this.#size };
    const id = await ipc.terminalOpen(source, opened, (message) => {
      if (this.#closed) return;
      if (message instanceof ArrayBuffer) {
        const bytes = new Uint8Array(message);
        this.#sink.write(bytes, () => this.#drawn(bytes.byteLength));
      } else this.#sink.event(message);
    });
    // A aba pode ter sido fechada enquanto a conexão abria.
    if (this.#closed) return ipc.terminalClose(id);
    this.#id = id;
    this.#flushAck();
    void this.#pump();
    if (opened.cols !== this.#size.cols || opened.rows !== this.#size.rows) this.resize(this.#size);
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

  /** Um envio por vez: comandos assíncronos simultâneos poderiam chegar fora de ordem. */
  write(data: string) {
    this.#input += data;
    void this.#pump();
  }
  async #pump() {
    if (this.#sending || !this.#id || this.#closed) return;
    this.#sending = true;
    try {
      while (this.#input && !this.#closed) {
        const data = this.#input;
        this.#input = "";
        await ipc.terminalWrite(this.#id, data);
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
