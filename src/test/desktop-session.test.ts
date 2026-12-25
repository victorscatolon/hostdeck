import { beforeEach, describe, expect, it, vi } from "vitest";
import type { DesktopEvent } from "@/ipc/bindings/DesktopEvent";
import type { DesktopInput } from "@/ipc/bindings/DesktopInput";
import * as ipc from "@/ipc/commands";
import { SharedClipboard } from "@/lib/desktop/clipboard";
import { Painter } from "@/lib/desktop/painter";
import { DesktopSession } from "@/lib/desktop/session";
import type { Frame } from "@/lib/desktop/wire";
import { copyText, pasteText } from "@/lib/clipboard";

vi.mock("@/ipc/commands", () => {
  const done = () => vi.fn(() => Promise.resolve());
  return { desktopOpen: vi.fn(), desktopInput: vi.fn(), desktopResize: done(), desktopAck: done(), desktopClipboard: done(), desktopClose: done(), opCancel: done() };
});
vi.mock("@/lib/clipboard", () => ({ copyText: vi.fn(() => Promise.resolve()), pasteText: vi.fn() }));

const tick = () => new Promise((r) => setTimeout(r));
const emptyFrame = () => new Uint8Array([1, 0, 0, 0, 4, 0, 4, 0]).buffer;
const move = (x: number, buttons = 0): DesktopInput => ({ type: "pointer", x, y: 0, buttons });
const key = (code: string, down = true): DesktopInput => ({ type: "key", code, key: code, down });

function setup() {
  let send!: (m: ArrayBuffer | DesktopEvent) => void;
  let answer!: (id: string) => void;
  vi.mocked(ipc.desktopOpen).mockImplementation((_op, _id, _w, _h, onMessage) => {
    send = onMessage;
    return new Promise((r) => (answer = r));
  });
  // Each batch waits for the test to let it finish.
  const batches: DesktopInput[][] = [];
  const pending: { done: () => void; fail: (e: unknown) => void }[] = [];
  vi.mocked(ipc.desktopInput).mockImplementation((_id, events) => {
    batches.push(events);
    return new Promise((done, fail) => pending.push({ done, fail }));
  });
  const sink = { event: vi.fn(), frame: vi.fn((_: Frame, drawn: () => void) => drawn()), cursor: vi.fn(), sound: vi.fn(), failed: vi.fn() };
  const session = new DesktopSession(sink);
  const opened = session.open("c", { width: 800, height: 600 });
  return { session, sink, batches, opened, send: (m: ArrayBuffer | DesktopEvent) => send(m), answer: async () => (answer("s"), opened), finish: async () => (pending.shift()?.done(), tick()), refuse: async (e: unknown) => (pending.shift()?.fail(e), tick()) };
}
beforeEach(() => void vi.clearAllMocks());

describe("remote desktop session", () => {
  it("takes messages that arrive before the id, and acknowledges them after it", async () => {
    const s = setup();
    s.send({ type: "connected", width: 4, height: 4, name: "", insecure: false, canResize: true });
    s.send(emptyFrame());
    expect(s.sink.event).toHaveBeenCalledOnce();
    expect(s.sink.frame).toHaveBeenCalledOnce();
    expect(ipc.desktopAck).not.toHaveBeenCalled();
    await s.answer();
    expect(ipc.desktopAck).toHaveBeenCalledExactlyOnceWith("s");
  });
  it("sends one batch at a time, with the moves joined and everything else kept", async () => {
    const s = setup();
    await s.answer();
    s.session.input(key("A"));
    for (const e of [move(1), move(2), move(3, 1), move(4, 1), move(5, 1), move(6, 0), key("B"), key("B", false), move(7), move(8)]) s.session.input(e);
    await tick();
    expect(s.batches).toEqual([[key("A")]]);
    await s.finish();
    expect(s.batches[1]).toEqual([move(2), move(3, 1), move(5, 1), move(6, 0), key("B"), key("B", false), move(8)]);
  });
  it("joins the wheel within its limits and drops repeats that did not leave", async () => {
    const s = setup();
    await s.answer();
    const wheel = (dy: number): DesktopInput => ({ type: "wheel", x: 1, y: 1, dx: 0, dy });
    s.session.input(key("X"));
    for (const n of [100, 20, 20]) s.session.input(wheel(n));
    s.session.input(key("A"));
    s.session.input(key("A"), true);
    s.session.input(key("A"), true);
    await s.finish();
    expect(s.batches[1]).toEqual([wheel(120), wheel(20), key("A")]);
  });
  it("releases everything once, and only if something was pressed", async () => {
    const s = setup();
    await s.answer();
    s.session.input({ type: "releaseAll" });
    s.session.input(move(1));
    s.session.input({ type: "releaseAll" });
    await s.finish();
    s.session.input(move(2, 1));
    s.session.input({ type: "releaseAll" });
    s.session.input({ type: "releaseAll" });
    s.session.input(move(3, 1));
    for (let i = 0; i < 4; i++) await s.finish();
    expect(s.batches.flat()).toEqual([move(1), move(2, 1), { type: "releaseAll" }, move(3, 1)]);
  });
  it("what is delivered keeps its place, even when it fails", async () => {
    const s = setup();
    await s.answer();
    const order: string[] = [];
    s.session.input(key("A"));
    s.session.deliver(() => (order.push(`task after ${s.batches.length}`), Promise.reject(new Error("no clipboard"))));
    s.session.input(key("V"));
    await s.finish();
    expect(order).toEqual(["task after 1"]);
    expect(s.batches[1]).toEqual([key("V")]);
    expect(s.sink.failed).not.toHaveBeenCalled();
  });
  it("asks for a size once, unless it is already the one of the screen", async () => {
    const s = setup();
    await s.answer();
    s.send({ type: "connected", width: 1024, height: 768, name: "", insecure: false, canResize: true });
    s.session.resize({ width: 1024, height: 768 });
    s.session.resize({ width: 800, height: 600 });
    s.session.resize({ width: 800, height: 600 });
    expect(ipc.desktopResize).toHaveBeenCalledExactlyOnceWith("s", 800, 600);
  });
  it("closing while it opens cancels, and closes what opened anyway", async () => {
    const s = setup();
    s.session.close();
    expect(ipc.opCancel).toHaveBeenCalledWith(vi.mocked(ipc.desktopOpen).mock.calls[0][0]);
    await s.answer();
    expect(ipc.desktopClose).toHaveBeenCalledWith("s");
    s.send(emptyFrame());
    expect(s.sink.frame).not.toHaveBeenCalled();
  });
  it("prefers the reason of the end to the failure of the input", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      for (const told of [true, false]) {
        const s = setup();
        const answered = s.answer();
        await answered;
        s.session.input(key("A"));
        const refused = s.refuse(new Error("not found"));
        await vi.advanceTimersByTimeAsync(1);
        await refused;
        // The pane closes the session when it hears why.
        if (told) s.session.close();
        await vi.advanceTimersByTimeAsync(5000);
        expect(s.sink.failed).toHaveBeenCalledTimes(told ? 0 : 1);
      }
    } finally {
      vi.useRealTimers();
    }
  });
  it("a message that cannot be read ends it", async () => {
    const s = setup();
    await s.answer();
    s.send(new ArrayBuffer(3));
    expect(s.sink.failed).toHaveBeenCalledOnce();
  });
});

describe("pace of the frames", () => {
  const frames: FrameRequestCallback[] = [];
  const run = () => frames.splice(0).forEach((f) => f(0));
  beforeEach(() => {
    frames.length = 0;
    vi.stubGlobal("requestAnimationFrame", (f: FrameRequestCallback) => frames.push(f));
    vi.stubGlobal("cancelAnimationFrame", () => (frames.length = 0));
    return () => vi.unstubAllGlobals();
  });
  const frame = (width: number): Frame => ({ type: "frame", screen: { width, height: 10 }, rects: [] });

  it("acknowledges after drawing, together with the monitor", () => {
    const resized = vi.fn();
    const painter = new Painter(document.createElement("canvas"), resized);
    const drawn = vi.fn();
    painter.add(frame(20), drawn);
    painter.add(frame(20), drawn);
    expect(drawn).not.toHaveBeenCalled();
    expect(frames).toHaveLength(1);
    run();
    expect(drawn).toHaveBeenCalledTimes(2);
    expect(resized).toHaveBeenCalledExactlyOnceWith({ width: 20, height: 10 });
  });
  it("hidden, it keeps the frames, and recovers by itself when shown", () => {
    const painter = new Painter(document.createElement("canvas"), () => undefined);
    const drawn = vi.fn();
    painter.add(frame(20), drawn);
    painter.shown = false;
    painter.add(frame(20), drawn);
    run();
    expect(drawn).not.toHaveBeenCalled();
    painter.shown = true;
    run();
    expect(drawn).toHaveBeenCalledTimes(2);
  });
});

describe("shared clipboard", () => {
  it("sends new text only, and never what came from there", async () => {
    const shared = new SharedClipboard(() => true);
    vi.mocked(pasteText).mockResolvedValue("one");
    await shared.send("s");
    await shared.send("s");
    expect(ipc.desktopClipboard).toHaveBeenCalledExactlyOnceWith("s", "one");
    await shared.receive("two\nlines");
    expect(copyText).toHaveBeenCalledWith("two\nlines");
    vi.mocked(pasteText).mockResolvedValue("two\r\nlines");
    await shared.send("s");
    expect(ipc.desktopClipboard).toHaveBeenCalledOnce();
  });
  it("sends nothing if the vault is locked while it reads", async () => {
    let allowed = true;
    vi.mocked(pasteText).mockImplementation(() => ((allowed = false), Promise.resolve("secret")));
    await new SharedClipboard(() => allowed).send("s");
    expect(ipc.desktopClipboard).not.toHaveBeenCalled();
    vi.mocked(pasteText).mockClear();
    await new SharedClipboard(() => false).send("s");
    expect(pasteText).not.toHaveBeenCalled();
  });
});
