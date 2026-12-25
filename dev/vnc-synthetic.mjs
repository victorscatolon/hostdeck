// VNC server that animates a whole screen, to measure the way from the decoder to the canvas.
//
//   node dev/vnc-synthetic.mjs 45999 [--partial] [--noise] [--size=1920x1080] [--fps=60]
//
// It has no password and only listens on this computer. Each picture goes out when the client asks for
// it, up to `--fps`, without compression. `--partial` only sends a 480x270 square that moves, and
// `--noise` a picture that cannot be compressed, worse than any video.
// Every second it prints the pictures sent, the traffic and the input received.
import { randomFillSync } from "node:crypto";
import { createServer } from "node:net";
import { parseArgs } from "node:util";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    partial: { type: "boolean", default: false },
    noise: { type: "boolean", default: false },
    size: { type: "string", default: "1920x1080" },
    fps: { type: "string", default: "60" },
  },
});
const port = Number(positionals[0] ?? 45999);
const [width, height] = values.size.split("x").map(Number);
const interval = 1000 / Number(values.fps);
if (![port, width, height].every((n) => Number.isInteger(n) && n > 0 && n < 65536) || !(interval > 0 && interval < Infinity)) {
  console.error("usage: node dev/vnc-synthetic.mjs <port> [--partial] [--noise] [--size=1920x1080] [--fps=60]");
  process.exit(1);
}

// Two screens of a pattern that repeats: sending from another row each time costs nothing to draw.
const PERIOD = 256;
const pattern = Buffer.alloc(width * (height + PERIOD) * 4);
const words = new Uint32Array(pattern.buffer, pattern.byteOffset, pattern.length / 4);
for (let y = 0; y < height + PERIOD; y++)
  for (let x = 0; x < width; x++) {
    const row = y % PERIOD;
    words[y * width + x] = ((x + row) & 255) | (row << 8) | (((x ^ row) & 255) << 16);
  }

if (values.noise) for (let i = 0; i < pattern.length; i += 65536) randomFillSync(pattern, i, Math.min(65536, pattern.length - i));

function rect(x, y, w, h) {
  const b = Buffer.alloc(12);
  [x, y, w, h].forEach((n, i) => b.writeUInt16BE(n, i * 2));
  return b;
}
const UPDATE = Buffer.from([0, 0, 0, 1]);

/** Pieces of the picture number `n`. */
function picture(n, whole) {
  const shift = (n * 4) % PERIOD;
  if (whole) return [UPDATE, rect(0, 0, width, height), pattern.subarray(shift * width * 4, (shift + height) * width * 4)];
  const [w, h] = [Math.min(480, width), Math.min(270, height)];
  const bounce = (step, room) => (room ? Math.abs(((n * step) % (2 * room)) - room) : 0);
  const [x, y] = [bounce(8, width - w), bounce(5, height - h)];
  const rows = Buffer.allocUnsafe(w * h * 4);
  for (let i = 0; i < h; i++) {
    const from = ((i + shift) * width + x) * 4;
    pattern.copy(rows, i * w * 4, from, from + w * 4);
  }
  return [UPDATE, rect(x, y, w, h), rows];
}

function serve(socket) {
  const stats = { pictures: 0, bytes: 0, inputs: 0 };
  const waiting = [];
  let received = Buffer.alloc(0);
  let wake = () => {};
  /** Next `n` bytes the client sends. */
  async function read(n) {
    while (received.length < n) {
      if (waiting.length === 0) await new Promise((r) => (wake = r));
      else received = Buffer.concat([received, ...waiting.splice(0)]);
      if (socket.destroyed) throw new Error("closed");
    }
    const out = received.subarray(0, n);
    received = received.subarray(n);
    return out;
  }

  let number = 0;
  let next = 0;
  let timer;
  let asked = null;
  function send() {
    timer = undefined;
    const whole = !values.partial || asked === "whole";
    asked = null;
    next = Math.max(next + interval, performance.now() - interval);
    const pieces = picture(number++, whole);
    socket.cork();
    for (const p of pieces) {
      stats.bytes += p.length;
      socket.write(p);
    }
    socket.uncork();
    stats.pictures++;
  }
  function ask(incremental) {
    if (!incremental) asked = "whole";
    asked ??= "changes";
    timer ??= setTimeout(send, Math.max(0, next - performance.now()));
  }

  async function talk() {
    socket.write("RFB 003.008\n");
    await read(12);
    socket.write(Buffer.from([1, 1])); // no password
    await read(1);
    socket.write(Buffer.alloc(4));
    await read(1);
    const name = Buffer.from("synthetic");
    const init = Buffer.alloc(24);
    init.writeUInt16BE(width, 0);
    init.writeUInt16BE(height, 2);
    // 32 bits, 24 of colour, little-endian; red, green, blue.
    init.set([32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16], 4);
    init.writeUInt32BE(name.length, 20);
    socket.write(Buffer.concat([init, name]));
    for (;;) {
      const kind = (await read(1))[0];
      if (kind === 0) await read(19);
      else if (kind === 2) await read((await read(3)).readUInt16BE(1) * 4);
      else if (kind === 3) ask((await read(9))[0] !== 0);
      else if (kind === 4) await read(7);
      else if (kind === 5) await read(5);
      else if (kind === 6) await read((await read(7)).readUInt32BE(3));
      else throw new Error(`unknown message ${kind}`);
      if (kind >= 4) stats.inputs++;
    }
  }

  socket.setNoDelay(true);
  socket.on("data", (data) => {
    waiting.push(data);
    wake();
  });
  const report = setInterval(() => {
    console.log(`${stats.pictures} fps, ${(stats.bytes / 1e6).toFixed(0)} MB/s, ${stats.inputs} inputs`);
    Object.assign(stats, { pictures: 0, bytes: 0, inputs: 0 });
  }, 1000);
  socket.on("error", () => {});
  socket.on("close", () => {
    clearInterval(report);
    clearTimeout(timer);
    wake();
    console.log("disconnected");
  });
  console.log("connected");
  talk().catch((e) => {
    if (!socket.destroyed) console.error(e.message);
    socket.destroy();
  });
}

createServer(serve).listen(port, "127.0.0.1", () => {
  console.log(`VNC on 127.0.0.1:${port}, ${width}x${height}${values.partial ? ", partial" : ""}`);
});
