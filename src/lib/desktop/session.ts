/** Ties the pane to a core session: messages, order of the input, acknowledgements and closing. */
import type { DesktopEvent } from "@/ipc/bindings/DesktopEvent";
import type { DesktopInput } from "@/ipc/bindings/DesktopInput";
import * as ipc from "@/ipc/commands";
import { parseMessage, type Frame, type RemoteCursor, type Size, type Sound } from "./wire";

/** How long the reason of an end may take after the input starts to fail. */
const END_DELAY = 1500;

export interface DesktopSink {
  event: (event: DesktopEvent) => void;
  /** `drawn` lets the core send the next one. */
  frame: (frame: Frame, drawn: () => void) => void;
  cursor: (cursor: RemoteCursor) => void;
  sound: (sound: Sound) => void;
  failed: (error: unknown) => void;
}

/** `loose` marks what may be replaced or dropped while it waits. */
type Item = { event: DesktopInput; loose: boolean } | { task: (id: string) => Promise<void> };

export class DesktopSession {
  readonly #op = crypto.randomUUID();
  #id: string | null = null;
  #closed = false;
  /** Frames drawn before the id was known. */
  #owed = 0;
  #queue: Item[] = [];
  #sending = false;
  #buttons = 0;
  /** Something may be held on the remote computer. */
  #holding = false;
  #size: Size | null = null;
  #endTimer: ReturnType<typeof setTimeout> | undefined;
  readonly #sink: DesktopSink;

  constructor(sink: DesktopSink) {
    this.#sink = sink;
  }

  async open(connectionId: string, size: Size): Promise<void> {
    this.#size = size;
    const id = await ipc.desktopOpen(this.#op, connectionId, size.width, size.height, (message) => this.#receive(message));
    // Cancelled or ended while the answer was on its way.
    if (this.#closed) return void ipc.desktopClose(id).catch(() => undefined);
    this.#id = id;
    for (; this.#owed > 0; this.#owed--) this.#ack();
    void this.#pump();
  }

  /** The first messages may arrive before the answer of `desktopOpen`. */
  #receive(message: ArrayBuffer | DesktopEvent) {
    if (this.#closed) return;
    if (!(message instanceof ArrayBuffer)) {
      if (message.type === "connected") this.#size = { width: message.width, height: message.height };
      return this.#sink.event(message);
    }
    try {
      const content = parseMessage(message);
      if (content.type === "frame") this.#sink.frame(content, () => this.#ack());
      else if (content.type === "cursor") this.#sink.cursor(content);
      else this.#sink.sound(content);
    } catch (e) {
      this.#sink.failed(e);
    }
  }

  #ack() {
    if (this.#closed) return;
    if (this.#id) void ipc.desktopAck(this.#id).catch(() => undefined);
    else this.#owed++;
  }

  /** `repeat` is a key the keyboard repeats by itself: useless if the previous one did not even leave. */
  input(event: DesktopInput, repeat = false) {
    if (this.#closed || (event.type === "releaseAll" && !this.#holding)) return;
    if (event.type === "key" || (event.type === "pointer" && event.buttons)) this.#holding = true;
    const last = this.#queue.at(-1);
    const waiting = last && "event" in last ? last : undefined;
    let loose = false;
    if (event.type === "pointer") {
      // Only the position changed. The place where a button was pressed or released is never replaced.
      loose = event.buttons === this.#buttons;
      this.#buttons = event.buttons;
      if (loose && waiting?.loose && waiting.event.type === "pointer") {
        waiting.event = event;
        return;
      }
    } else if (event.type === "wheel") {
      const before = waiting?.event;
      if (before?.type === "wheel" && Math.abs(before.dx + event.dx) < 128 && Math.abs(before.dy + event.dy) < 128) {
        waiting!.event = { ...event, dx: before.dx + event.dx, dy: before.dy + event.dy };
        return;
      }
    } else if (event.type === "releaseAll") {
      this.#buttons = 0;
      this.#holding = false;
    } else if (repeat && waiting?.event.type === "key" && waiting.event.down && waiting.event.code === event.code && waiting.event.key === event.key) return;
    this.#queue.push({ event, loose });
    void this.#pump();
  }
  /** Something else that must happen between what was typed before and after it. Its failure does not end the session. */
  deliver(task: (id: string) => Promise<void>) {
    if (this.#closed) return;
    this.#queue.push({ task });
    void this.#pump();
  }

  /** One send at a time: concurrent async commands could arrive out of order. */
  async #pump() {
    if (this.#sending || !this.#id || this.#closed) return;
    this.#sending = true;
    try {
      // `close` empties the queue.
      while (this.#queue.length) {
        const [first] = this.#queue;
        if ("task" in first) {
          this.#queue.shift();
          await first.task(this.#id).catch(() => undefined);
          continue;
        }
        const end = this.#queue.findIndex((x) => "task" in x);
        const events = this.#queue.splice(0, end < 0 ? this.#queue.length : end).flatMap((x) => ("event" in x ? [x.event] : []));
        await ipc.desktopInput(this.#id, events);
      }
    } catch (e) {
      this.#queue = [];
      // The remote computer is gone, and `disconnected` says why.
      if (!this.#closed) this.#endTimer ??= setTimeout(() => this.#sink.failed(e), END_DELAY);
    } finally {
      this.#sending = false;
    }
  }

  /** Asks once for each size, because the remote computer may refuse it. */
  resize(size: Size) {
    if (!this.#id || this.#closed || (this.#size?.width === size.width && this.#size.height === size.height)) return;
    this.#size = size;
    void ipc.desktopResize(this.#id, size.width, size.height).catch(() => undefined);
  }

  /** Also cancels a connection still opening. */
  close() {
    if (this.#closed) return;
    this.#closed = true;
    this.#queue = [];
    clearTimeout(this.#endTimer);
    void (this.#id ? ipc.desktopClose(this.#id) : ipc.opCancel(this.#op)).catch(() => undefined);
  }
}
