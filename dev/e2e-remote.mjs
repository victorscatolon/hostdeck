/**
 * End to end of the remote connections on the real app (WebView2 + core). Windows only. The executable has its own
 * identifier and debugging port, so that it runs next to an installed Portopus:
 *   pnpm tauri build --no-bundle --config dev/e2e-remote.conf.json
 *   docker compose -f docker/compose.yml up -d --build ssh telnetd vnc xrdp
 * Usage: node dev/e2e-remote.mjs <path to portopus.exe> [filter]. SHOTS_DIR=folder keeps screenshots.
 * The filter `^speed` only measures the screens and needs no service. Uses a disposable data folder.
 */
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright-core";

const exe = process.argv[2];
assert(exe, "give the path to the executable");
const CDP = "http://127.0.0.1:9380";
const PASSWORD = "test master password";
const dir = mkdtempSync(join(tmpdir(), "portopus-e2e-remote-"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const problems = [];
assert(!(await fetch(`${CDP}/json/version`).catch(() => null)), "the debugging port is in use by another program");

async function launch(profile) {
  const child = spawn(exe, [], {
    env: { ...process.env, PORTOPUS_DATA_DIR: join(dir, profile, "data"), WEBVIEW2_USER_DATA_FOLDER: join(dir, profile, "webview"), PORTOPUS_LOG: "warn" },
    stdio: ["ignore", "inherit", "inherit"],
  });
  const started = Date.now();
  for (;;) {
    try {
      const browser = await chromium.connectOverCDP(CDP, { timeout: 2000 });
      const page = browser.contexts()[0]?.pages()[0];
      if (page) {
        await page.locator("input[type=password]").first().waitFor({ timeout: 15_000 });
        page.setDefaultTimeout(12_000);
        page.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));
        page.on("console", (m) => m.type() === "error" && problems.push(`console: ${m.text()}`));
        return { child, browser, page };
      }
      await browser.close();
    } catch (e) {
      if (child.exitCode !== null) throw new Error(`the app exited with code ${child.exitCode}`, { cause: e });
      if (Date.now() - started > 40_000) throw e;
    }
    await sleep(100);
  }
}
/** Closes the window as the user does (WM_CLOSE): what is pending has to be saved. */
async function quit() {
  await app.browser.close().catch(() => undefined);
  try {
    execFileSync("taskkill", ["/PID", String(app.child.pid)], { stdio: "ignore" });
  } catch {
    /* already gone */
  }
  for (let i = 0; i < 100 && app.child.exitCode === null; i++) await sleep(100);
  const clean = app.child.exitCode !== null;
  if (!clean) app.child.kill();
  return clean;
}
let app;
let page;
const ipc = async (cmd, args = {}) => {
  const r = await page.evaluate(([c, a]) => globalThis.__TAURI_INTERNALS__.invoke(c, a).then((ok) => ({ ok }), (error) => ({ error })), [cmd, args]);
  if (r.error) throw Object.assign(new Error(`${cmd}: ${JSON.stringify(r.error)}`), r.error);
  return r.ok;
};
const eventually = async (what, check, ms = 12_000) => {
  const end = Date.now() + ms;
  let last;
  while (Date.now() < end) {
    try {
      const v = await check();
      if (v) return v;
    } catch (e) {
      last = e;
    }
    await sleep(120);
  }
  throw new Error(`did not happen: ${what}${last ? ` (${last.message})` : ""}`);
};
const shot = (name) => process.env.SHOTS_DIR && page.screenshot({ path: join(process.env.SHOTS_DIR, `${name}.png`) });
async function create() {
  const fields = page.locator("input[type=password]");
  await fields.nth(0).fill(PASSWORD);
  await fields.nth(1).fill(PASSWORD);
  await page.keyboard.press("Enter");
  await page.locator("[data-test=kit]").waitFor();
  await page.getByRole("checkbox").first().click();
  await page.getByRole("button", { name: "Continue" }).click();
}
async function unlock() {
  await page.locator("input[type=password]").first().fill(PASSWORD);
  // A key sent while the window is still appearing is lost.
  await page.getByRole("button", { name: "Unlock", exact: true }).click();
  await eventually("unlocked", async () => (await ipc("vault_status")).state === "unlocked");
}

const filter = process.argv[3] ? new RegExp(process.argv[3]) : null;
const SSH_PORT = Number(process.env.PORTOPUS_TEST_SSH_PORT ?? 42022);
const secret = (value) => ipc("secret_set", { id: null, value });
const save = (kind, value) => ipc("entity_save", { kind, value: { id: "", tags: [], ...value } });
const desktop = (name, extra) => save("remoteDesktop", { name, protocol: "vnc", hostId: null, address: "127.0.0.1", clipboard: true, ...extra });
/** The interface only reads again what other parts of the core changed. */
const reload = async () => {
  await page.reload();
  await page.locator("#sidebar-search, input[type=password]").first().waitFor();
  if ((await ipc("vault_status")).state !== "unlocked") await unlock();
};
const openRemote = async (name) => {
  await page.getByRole("treeitem", { name }).first().dblclick();
  return page.locator(`section[aria-label="${name}"]`).last();
};
const screenOf = async (name, ms = 30_000) => {
  const pane = await openRemote(name);
  await eventually(
    `${name} connected`,
    async () => {
      const accept = page.getByRole("button", { name: "Trust and connect" }).or(page.getByRole("button", { name: /accept|trust/i })).first();
      if (await accept.isVisible()) await accept.click();
      return pane.locator('[data-desktop="open"]').isVisible();
    },
    ms,
  );
  return pane;
};
/** Sum of a sample of the picture: tells a drawn screen from a black one, and one picture from another. */
const picture = (pane) =>
  pane.locator("canvas").first().evaluate((c) => {
    const { data } = c.getContext("2d").getImageData(0, 0, c.width, c.height);
    let sum = 0;
    let lit = 0;
    for (let i = 0; i < data.length; i += 4) {
      const v = data[i] + data[i + 1] + data[i + 2];
      sum = (sum * 31 + v) >>> 0;
      if (v) lit++;
    }
    return { sum, lit: lit / (data.length / 4), width: c.width, height: c.height };
  });
const closePane = () => page.keyboard.press("Control+Alt+Enter").then(() => page.getByRole("button", { name: /^Close pane/ }).last().click());

/** Drawn frames per second and longest pause of the interface, with a synthetic server. */
async function measure(name, args, minimum) {
  const server = spawn(process.execPath, ["dev/vnc-synthetic.mjs", "45999", ...args], { stdio: "ignore" });
  try {
    await page.evaluate(() => {
      const draw = CanvasRenderingContext2D.prototype.putImageData;
      globalThis.__drawn ??= { frames: new Set(), pixels: 0 };
      if (!globalThis.__drawn.on) {
        globalThis.__drawn.on = true;
        CanvasRenderingContext2D.prototype.putImageData = function (image, ...rest) {
          globalThis.__drawn.frames.add(document.timeline.currentTime);
          globalThis.__drawn.pixels += image.width * image.height;
          return draw.call(this, image, ...rest);
        };
      }
    });
    await screenOf("Synthetic");
    const r = await page.evaluate(async () => {
      const d = globalThis.__drawn;
      await new Promise((go) => setTimeout(go, 1000));
      d.frames.clear();
      d.pixels = 0;
      const gaps = [];
      let last = performance.now();
      const begin = last;
      while (performance.now() - begin < 6000) {
        await new Promise((go) => requestAnimationFrame(go));
        gaps.push(performance.now() - last);
        last = performance.now();
      }
      gaps.sort((a, b) => a - b);
      const seconds = (performance.now() - begin) / 1000;
      return { fps: d.frames.size / seconds, mpx: d.pixels / seconds / 1e6, p99: gaps[Math.floor(gaps.length * 0.99)], max: gaps.at(-1) };
    });
    console.log(`       ${name}: ${r.fps.toFixed(1)} fps, ${r.mpx.toFixed(0)} Mpx/s; pause of the interface p99 ${r.p99.toFixed(0)} ms, longest ${r.max.toFixed(0)} ms`);
    // The terminal has to answer while the screen is busy.
    const typed = await page.evaluate(async () => {
      const T = globalThis.__TAURI_INTERNALS__;
      const times = [];
      for (let i = 0; i < 40; i++) {
        const t = performance.now();
        await T.invoke("vault_status");
        times.push(performance.now() - t);
      }
      return times.sort((a, b) => a - b)[36];
    });
    console.log(`       ${name}: a command to the core answers in ${typed.toFixed(0)} ms (p90)`);
    await shot(`speed-${name}`);
    assert(r.fps >= minimum, `${r.fps.toFixed(1)} fps`);
    await closePane();
  } finally {
    server.kill();
  }
}

/** Without a window manager, the keys go to the window under the pointer. */
const IN_XTERM = { position: { x: 100, y: 80 } };
const ctx = {};
const steps = {
  async "speed: a full screen of 1920x1080"() {
    await measure("1080p", [], 30);
  },
  async "speed: a piece of the screen"() {
    await measure("partial", ["--partial"], 30);
  },
  async "speed: a full screen of 1920x1080 that cannot be compressed"() {
    await measure("1080p-noise", ["--noise"], 0);
  },
  async "speed: a full screen of 3840x2160"() {
    await measure("4K", ["--size=3840x2160"], 0);
  },
  async "VNC: shows the screen, takes the keyboard and follows the size"() {
    const pane = await screenOf("VNC box");
    const before = await eventually("picture", async () => (await picture(pane)).lit > 0.5 && picture(pane));
    await pane.locator("canvas").first().click();
    await page.keyboard.type("echo e2e");
    await eventually("typing changes the screen", async () => (await picture(pane)).sum !== before.sum);
    await shot("vnc");
    await closePane();
  },
  async "VNC: a wrong password is refused and explained"() {
    const pane = await openRemote("VNC wrong");
    await pane.locator('[data-desktop="failed"]').waitFor();
    await shot("vnc-wrong");
    await page.getByRole("button", { name: /^Close pane/ }).last().click();
  },
  async "VNC: through an SSH host"() {
    const pane = await screenOf("VNC tunnel");
    await eventually("picture", async () => (await picture(pane)).lit > 0.5);
    assert.equal(await pane.getByText("not encrypted").count(), 0);
    await closePane();
  },
  async "RDP: asks about the certificate, shows the screen and takes the keyboard"() {
    const pane = await screenOf("RDP box", 60_000);
    const before = await eventually("picture", async () => (await picture(pane)).lit > 0.3 && picture(pane), 30_000);
    await pane.locator("canvas").first().click(IN_XTERM);
    await page.keyboard.type("echo e2e");
    await eventually("typing changes the screen", async () => (await picture(pane)).sum !== before.sum);
    await shot("rdp");
    ctx.rdp = pane;
  },
  async "locking hides the screen and keeps the session"() {
    await ipc("vault_lock");
    await page.locator("input[type=password]").first().waitFor();
    await sleep(1500);
    await unlock();
    await ctx.rdp.locator('[data-desktop="open"]').waitFor();
    const before = await picture(ctx.rdp);
    await ctx.rdp.locator("canvas").first().click(IN_XTERM);
    await page.keyboard.type(" again");
    await eventually("the same session answers", async () => (await picture(ctx.rdp)).sum !== before.sum);
    await closePane();
  },
  async "Telnet: opens a terminal that answers"() {
    const pane = await openRemote("Telnet box");
    await pane.locator(".xterm").first().waitFor();
    const read = await terminalOf("Telnet box");
    await eventually("login", async () => /login:/.test(read.text()));
    await read.type("deck\r");
    await eventually("password", async () => /assword:/.test(read.text()));
    await read.type("deck-test\r");
    await eventually("prompt", async () => /[$#] /.test(read.text().split("assword:")[1] ?? ""));
    await read.type("stty size; echo e2e-$((40+2))\r");
    await eventually("answer", async () => /24 80[\s\S]*e2e-42/.test(read.text()));
    await read.close();
    await page.getByRole("button", { name: /^Close pane/ }).last().click();
  },
  async "X11: a program of the host reaches the X server of this computer"() {
    // Stands for VcXsrv: keeps the setup of the client and accepts it, without anything to show.
    let hello;
    const server = createServer((s) => s.on("error", () => undefined).once("data", (d) => ((hello = d), s.end(Buffer.from([1])))));
    const listening = await new Promise((done) => server.once("error", () => done(false)).listen(6000, "127.0.0.1", () => done(true)));
    if (!listening) return console.log("       skipped: port 6000 is in use");
    try {
      assert.equal((await ipc("x11_status")).available, true);
      hello = undefined;
      const read = await terminalOf("SSH box");
      await read.type("echo D=$DISPLAY; timeout 5 xdpyinfo; timeout 5 xeyes\r");
      await eventually("DISPLAY", async () => /D=\S*:1\d/.test(read.text()));
      await eventually("X11 setup", async () => hello?.length >= 12);
      assert(hello[0] === 0x6c || hello[0] === 0x42, "byte order of the X11 protocol");
      await read.close();
    } finally {
      server.close();
    }
  },
  async "a remote screen comes back with the workspace"() {
    const list = await ipc("entity_list", { kind: "remoteDesktop" });
    assert.equal(list.find((d) => d.name === "RDP box").protocol, "rdp");
    assert(await quit());
    app = await launch("a");
    page = app.page;
    await unlock();
    await page.getByRole("treeitem", { name: "VNC box" }).first().waitFor();
    await screenOf("RDP box", 60_000);
  },
};
/** Terminal opened by the core, without the interface. */
async function terminalOf(name) {
  const entry = ctx.saved[name];
  const source = entry.kind ? { type: "connection", connectionId: entry.id } : { type: "ssh", hostId: entry.id, cwd: null };
  let text = "";
  const slot = `t${Date.now()}`;
  await page.exposeFunction(slot, (part) => void (text += part));
  const opening = page.evaluate(
    async ([where, from]) => {
      const T = globalThis.__TAURI_INTERNALS__;
      const decoder = new TextDecoder();
      const id = T.transformCallback((m) => {
        const body = m.message ?? m;
        if (body instanceof ArrayBuffer) void globalThis[where](decoder.decode(body, { stream: true }));
      });
      return (await T.invoke("terminal_open", { source: from, size: { cols: 80, rows: 24 }, channel: `__CHANNEL__:${id}` })).id;
    },
    [slot, source],
  );
  const accept = page.getByRole("button", { name: /accept|trust/i }).first();
  const id = await Promise.race([opening, accept.click({ timeout: 20_000 }).then(() => opening, () => opening)]);
  return { text: () => text, type: (data) => ipc("terminal_write", { id, data }), close: () => ipc("terminal_close", { id }) };
}

app = await launch("a");
page = app.page;
await create();
{
  const passwordSecretId = await secret("deck-test");
  const auth = { methods: ["password"], passwordSecretId, keySecretId: null, keyPath: null, passphraseSecretId: null };
  const ssh = await save("host", { name: "SSH box", address: "127.0.0.1", port: SSH_PORT, username: "deck", auth, x11: true });
  await desktop("Synthetic", { port: 45999 });
  await desktop("VNC box", { port: 45900, passwordSecretId });
  await desktop("VNC wrong", { port: 45900, passwordSecretId: await secret("nope") });
  await desktop("VNC tunnel", { hostId: ssh.id, address: "vnc", port: 5900, passwordSecretId });
  await desktop("RDP box", { protocol: "rdp", port: 43389, username: "deck", passwordSecretId });
  const telnet = await save("terminalConnection", { name: "Telnet box", kind: "telnet", address: "127.0.0.1", port: 42023 });
  ctx.saved = { "SSH box": ssh, "Telnet box": telnet };
  await reload();
}

let failed = 0;
for (const [name, step] of Object.entries(steps)) {
  if (filter && !filter.test(name)) continue;
  const t = Date.now();
  try {
    await step();
    console.log(`ok     ${name} (${Date.now() - t} ms)`);
  } catch (e) {
    failed++;
    console.log(`FAILED ${name}\n       ${String(e.message).split("\n").slice(0, 8).join("\n       ")}`);
    await page?.screenshot({ path: join(process.env.SHOTS_DIR ?? tmpdir(), `remote-e2e-failure-${failed}.png`) }).catch(() => undefined);
  }
}
for (const p of new Set(problems)) console.log(`page warning: ${p.slice(0, 300)}`);
if (app) await quit();
await sleep(500);
rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
console.log(failed ? `${failed} step(s) failed` : "all passed");
process.exit(failed ? 1 : 0);
