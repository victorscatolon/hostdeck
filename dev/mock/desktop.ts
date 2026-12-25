/**
 * Remote desktops of the simulator: a screen drawn here that answers to the keyboard and the mouse, with the pace of the core
 * (two frames without acknowledgement). `__mock.desktop` chooses how the next connections go, ends a session, copies text on the
 * remote computer and tells what it received. `?desktop=refused` (or `slow`, `insecure`) chooses it from the start.
 */
import type { DesktopEvent } from "@/ipc/bindings/DesktopEvent";
import type { DesktopInput } from "@/ipc/bindings/DesktopInput";
import type { ErrorCode } from "@/ipc/bindings/ErrorCode";
import type { RemoteDesktop } from "@/ipc/bindings/RemoteDesktop";

interface Tools {
  fail: (code: ErrorCode, message?: string, detail?: string | null) => never;
  sender: <T>(channel: { id: number }) => (message: T) => void;
  cancelled: (opId: string) => boolean;
  desktops: () => RemoteDesktop[] | undefined;
}
interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}
interface Remote {
  send: (message: ArrayBuffer | DesktopEvent) => void;
  connection: RemoteDesktop;
  canvas: HTMLCanvasElement;
  dirty: Rect[];
  unacked: number;
  frames: number;
  pointer: { x: number; y: number; buttons: number };
  held: Set<string>;
  text: string;
  scroll: number;
  clipboard: string;
  timer: ReturnType<typeof setInterval>;
}

const MAX_UNACKED = 2;
const HAND = ["#.......", "##......", "#o#.....", "#oo#....", "#ooo#...", "#oooo#..", "#oo###..", "#o#o#...", "##.#o#..", "#..#o#..", "....#..."];

function message(size: number, fill: (view: DataView) => void) {
  const buffer = new ArrayBuffer(size);
  fill(new DataView(buffer));
  return buffer;
}
function cursor(): ArrayBuffer {
  const [width, height] = [HAND[0].length, HAND.length];
  return message(10 + width * height * 4, (view) => {
    view.setUint8(0, 3);
    [0, 0, width, height].forEach((n, i) => view.setUint16(2 + i * 2, n, true));
    HAND.forEach((line, y) => line.split("").forEach((ch, x) => view.setUint32(10 + (y * width + x) * 4, ch === "." ? 0 : ch === "#" ? 0x101418ff : 0xffffffff)));
  });
}
/** A short tone, in pieces, as the core sends it. */
function tone(piece: number): ArrayBuffer {
  const [rate, count] = [22_050, 1102];
  return message(8 + count * 4, (view) => {
    view.setUint8(0, 2);
    view.setUint8(1, 2);
    view.setUint32(4, rate, true);
    for (let i = 0; i < count; i++) {
      const value = Math.sin(((piece * count + i) * 2 * Math.PI * 440) / rate) * 1200;
      view.setInt16(8 + i * 4, value, true);
      view.setInt16(10 + i * 4, value, true);
    }
  });
}

export function desktopMock({ fail, sender, cancelled, desktops }: Tools) {
  const open = new Map<string, Remote>();
  const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));
  let next = 1;
  let outcome = new URLSearchParams(location.search).get("desktop");
  const of = (id: string) => open.get(id) ?? fail("notFound", "not found: remote desktop");
  const whole = (r: Remote): Rect => ({ x: 0, y: 0, width: r.canvas.width, height: r.canvas.height });

  function paint(r: Remote) {
    const g = r.canvas.getContext("2d", { willReadFrequently: true })!;
    const { width, height } = r.canvas;
    g.fillStyle = "#24516b";
    g.fillRect(0, 0, width, height);
    // One pixel wide, to see whether the scale is exact.
    g.strokeStyle = "#ffffff18";
    g.beginPath();
    for (let x = 0.5; x < width; x += 32) {
      g.moveTo(x, 0);
      g.lineTo(x, height);
    }
    for (let y = 0.5; y < height; y += 32) {
      g.moveTo(0, y);
      g.lineTo(width, y);
    }
    g.stroke();
    g.fillStyle = "#e9eef0";
    g.fillRect(60, 50, Math.min(620, width - 120), Math.min(330, height - 130));
    g.fillStyle = "#34454c";
    g.fillRect(60, 50, Math.min(620, width - 120), 28);
    g.font = "14px sans-serif";
    g.fillStyle = "#ffffff";
    g.fillText(`${r.connection.name}: ${width} x ${height}`, 72, 69);
    g.fillStyle = "#1b2326";
    g.font = "15px monospace";
    const { x, y, buttons } = r.pointer;
    [`pointer ${x}, ${y}  buttons ${buttons}  wheel ${r.scroll}`, `held    ${[...r.held].join(" ") || "nothing"}`, `typed   ${r.text}|`].forEach((line, i) => g.fillText(line, 76, 110 + i * 26));
    if (buttons) {
      g.fillStyle = "#d98a12";
      g.fillRect(x - 3, y - 3, 7, 7);
    }
    g.fillStyle = "#162f3e";
    g.fillRect(0, height - 34, width, 34);
  }
  /** The only part that changes by itself. */
  const strip = (r: Remote): Rect => ({ x: 0, y: r.canvas.height - 34, width: r.canvas.width, height: 34 });
  function animate(r: Remote) {
    const g = r.canvas.getContext("2d", { willReadFrequently: true })!;
    const { y, width, height } = strip(r);
    g.fillStyle = "#162f3e";
    g.fillRect(0, y, width, height);
    g.fillStyle = "#4dbdab";
    g.fillRect((Date.now() / 8) % width, y + 12, 60, 10);
    g.fillStyle = "#ffffff";
    g.font = "13px sans-serif";
    g.fillText(new Date().toLocaleTimeString("en-GB"), width - 74, y + 22);
  }

  function flush(r: Remote) {
    if (!r.dirty.length || r.unacked >= MAX_UNACKED) return;
    const g = r.canvas.getContext("2d", { willReadFrequently: true })!;
    const rects = r.dirty;
    r.dirty = [];
    const size = rects.reduce((n, x) => n + 8 + x.width * x.height * 3, 8);
    r.unacked++;
    r.frames++;
    r.send(
      message(size, (view) => {
        view.setUint8(0, 1);
        [rects.length, r.canvas.width, r.canvas.height].forEach((n, i) => view.setUint16(2 + i * 2, n, true));
        let at = 8;
        for (const x of rects) {
          [x.x, x.y, x.width, x.height].forEach((n, i) => view.setUint16(at + i * 2, n, true));
          const { data } = g.getImageData(x.x, x.y, x.width, x.height);
          const rgb = new Uint8Array(view.buffer, at + 8, (data.length / 4) * 3);
          for (let i = 0; i < rgb.length; i++) rgb[i] = data[Math.floor(i / 3) * 4 + (i % 3)]!;
          at += 8 + rgb.length;
        }
      }),
    );
  }
  function redraw(r: Remote) {
    paint(r);
    animate(r);
    r.dirty = [whole(r)];
  }
  function end(id: string, error: Extract<DesktopEvent, { type: "disconnected" }>["error"] = null) {
    const r = open.get(id);
    if (!r) return;
    clearInterval(r.timer);
    open.delete(id);
    r.send({ type: "disconnected", error });
  }

  function receive(r: Remote, event: DesktopInput) {
    if (event.type === "pointer") r.pointer = { x: event.x, y: event.y, buttons: event.buttons };
    else if (event.type === "wheel") r.scroll += event.dy;
    else if (event.type === "releaseAll") {
      r.held.clear();
      r.pointer.buttons = 0;
    } else if (!event.down) r.held.delete(event.code || event.key);
    else {
      r.held.add(event.code || event.key);
      if (r.held.has("ControlLeft") && event.code === "KeyV") r.text += r.clipboard;
      else if (event.key === "Backspace") r.text = r.text.slice(0, -1);
      else if (event.key.length === 1 && !r.held.has("ControlLeft")) r.text = (r.text + event.key).slice(-48);
    }
  }

  /* eslint-disable @typescript-eslint/no-explicit-any, @typescript-eslint/no-unsafe-argument, @typescript-eslint/no-unsafe-assignment, @typescript-eslint/no-unsafe-member-access */
  const commands: Record<string, (a: any) => unknown> = {
    desktop_open: async (a) => {
      const connection = desktops()?.find((d) => d.id === a.connectionId) ?? fail("notFound");
      for (let i = 0; i < (outcome === "slow" ? 100 : 5); i++) {
        await wait(60);
        if (cancelled(a.opId)) fail("cancelled");
      }
      if (outcome === "refused") fail("network", `could not connect to ${connection.address}`, "connection refused");
      const rdp = connection.protocol === "rdp";
      const [width, height] = rdp ? [a.width, a.height] : [1280, 800];
      const id = `desktop-${next++}`;
      const canvas = Object.assign(document.createElement("canvas"), { width, height });
      const r: Remote = { send: sender(a.channel), connection, canvas, dirty: [], unacked: 0, frames: 0, pointer: { x: 0, y: 0, buttons: 0 }, held: new Set(), text: "", scroll: 0, clipboard: "", timer: setInterval(() => {
        animate(r);
        if (!r.dirty.length) r.dirty = [strip(r)];
        flush(r);
      }, 50) };
      open.set(id, r);
      // Before the answer, as it may happen with the core.
      r.send({ type: "connected", width, height, name: "simulator", insecure: outcome === "insecure" || (!rdp && !connection.hostId), canResize: rdp });
      r.send(cursor());
      redraw(r);
      flush(r);
      if (connection.audio) for (let i = 0; i < 6; i++) r.send(tone(i));
      return id;
    },
    desktop_input: async (a) => {
      const r = of(a.id);
      // Slower than the events of the mouse, so that they have something to wait for.
      await wait(4);
      if (r.connection.viewOnly) return;
      for (const event of a.events as DesktopInput[]) receive(r, event);
      redraw(r);
      flush(r);
    },
    desktop_ack: (a) => {
      const r = of(a.id);
      r.unacked = Math.max(0, r.unacked - 1);
      flush(r);
    },
    desktop_resize: async (a) => {
      const r = of(a.id);
      await wait(80);
      Object.assign(r.canvas, { width: a.width, height: a.height });
      redraw(r);
    },
    desktop_clipboard: (a) => void (of(a.id).clipboard = a.text),
    desktop_close: (a) => {
      clearInterval(open.get(a.id)?.timer);
      open.delete(a.id);
    },
    "plugin:window|set_fullscreen": () => undefined,
  };
  /* eslint-enable */

  const latest = () => [...open.keys()].at(-1) ?? "";
  const control = {
    next: (value: "refused" | "slow" | "insecure" | null) => void (outcome = value),
    /** Without a code, the remote computer ends the session. */
    end: (code?: ErrorCode, text = "the connection was lost") => end(latest(), code ? { code, message: text, detail: null } : null),
    copy: (text: string) => open.get(latest())?.send({ type: "clipboard", text }),
    state: () => {
      const r = open.get(latest());
      return r && { width: r.canvas.width, height: r.canvas.height, frames: r.frames, unacked: r.unacked, pointer: r.pointer, held: [...r.held], text: r.text, scroll: r.scroll, clipboard: r.clipboard };
    },
  };
  return { commands, control };
}
