/**
 * Walks through the modules in the simulator and saves the animation of the README in docs/screenshots/tour.gif.
 * Usage: `pnpm dev:mock` in one terminal and `pnpm tour` in another. Needs ffmpeg in the PATH.
 *
 * Each frame is a screenshot with the time it stays on screen, so the result does not depend on the speed of the computer.
 */
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const BASE = process.env.MOCK_URL ?? "http://127.0.0.1:1421/";
const OUT = process.env.TOUR_OUT ?? fileURLToPath(new URL("../docs/screenshots/tour.gif", import.meta.url));
/** ffmpeg reads still images at 25 per second, so times are multiples of this. */
const TICK = 40;
const dir = mkdtempSync(join(tmpdir(), "hostdeck-tour-"));
const frames = [];
const problems = [];

const browser = await chromium.launch({ channel: process.env.BROWSER ?? "chrome", headless: true, args: ["--enable-unsafe-swiftshader"] });
try {
  const p = await browser.newPage({ viewport: { width: 1280, height: 800 }, reducedMotion: "reduce", colorScheme: "dark", locale: "en-US" });
  p.setDefaultTimeout(10_000);
  p.on("console", (m) => ["error", "warning"].includes(m.type()) && problems.push(m.text()));
  p.on("pageerror", (e) => problems.push(e.message));

  const frame = async (ms) => {
    const file = `${String(frames.length).padStart(4, "0")}.png`;
    await p.screenshot({ path: join(dir, file) });
    frames.push({ file, ms });
  };
  let at = { x: 640, y: 420 };
  const place = async (x, y) => {
    at = { x, y };
    await p.mouse.move(x, y);
    await p.evaluate(([left, top]) => Object.assign(document.getElementById("tour-cursor").style, { left: `${left}px`, top: `${top}px` }), [x, y]);
  };
  const click = async (target, { button = "left", settle = 400 } = {}) => {
    await target.scrollIntoViewIfNeeded();
    const box = await target.boundingBox();
    const [from, to] = [at, { x: box.x + box.width / 2, y: box.y + box.height / 2 }];
    for (const t of [0.15, 0.4, 0.68, 0.88, 0.97, 1]) {
      await place(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
      await frame(TICK);
    }
    await frame(TICK * 5);
    await p.mouse.click(to.x, to.y, { button });
    await p.waitForTimeout(settle);
  };
  const type = async (text) => {
    for (const part of text.match(/.{1,3}/gs)) {
      await p.keyboard.type(part);
      await p.waitForTimeout(40);
      await frame(TICK * 2);
    }
  };
  const caption = (text) => p.evaluate((value) => (document.getElementById("tour-caption").textContent = value), text);
  const rail = (name) => p.getByRole("navigation").first().getByRole("button", { name });
  const card = (host, name) => p.locator("article", { hasText: host }).first().getByRole("button", { name }).first();

  await p.goto(`${BASE}?theme=dark&agents`);
  await p.waitForSelector("nav", { timeout: 40_000 });
  await p.evaluate(() => {
    const cursor = document.createElement("div");
    cursor.id = "tour-cursor";
    Object.assign(cursor.style, { position: "fixed", zIndex: "2147483647", pointerEvents: "none", width: "22px", height: "28px", background: "#fff", clipPath: "polygon(0 0, 0 76%, 23% 58%, 40% 96%, 56% 89%, 40% 53%, 72% 53%)", filter: "none" });
    const caption = document.createElement("div");
    caption.id = "tour-caption";
    Object.assign(caption.style, { position: "fixed", zIndex: "2147483646", pointerEvents: "none", left: "50%", bottom: "44px", transform: "translateX(-50%)", padding: "8px 22px", borderRadius: "8px", background: "#4dbdab", color: "#08201c", font: "700 24px 'IBM Plex Sans Variable', sans-serif" });
    document.documentElement.append(cursor, caption);
  });
  await place(at.x, at.y);

  await caption("Hosts");
  await p.waitForTimeout(600);
  await frame(1600);

  await click(card("web-01", "Terminal"));
  await caption("Terminal");
  await p.locator(".xterm-helper-textarea").first().waitFor({ state: "attached" });
  await p.waitForTimeout(700);
  await type("systemctl status nginx");
  await p.keyboard.press("Enter");
  await p.waitForTimeout(500);
  await frame(1800);

  await click(rail("Deck"));
  await click(card("web-01", "Files"));
  await caption("Files");
  await p.getByText("artisan").first().waitFor();
  await p.waitForTimeout(400);
  await frame(1800);

  await click(rail("Deck"));
  await click(card("db-primary", "Database"));
  await caption("Databases");
  await p.locator(".cm-content:visible").first().click();
  await type("SELECT * FROM public.orders;");
  await p.keyboard.press("Escape");
  await p.keyboard.press("Control+Enter");
  await p.locator("canvas:visible").first().waitFor();
  await p.waitForTimeout(700);
  await frame(1800);

  await click(rail("Containers"));
  await caption("Containers");
  await p.waitForTimeout(3200);
  await frame(700);
  await click(p.getByRole("button", { name: "Show shop-api-1" }));
  await p.getByRole("log").getByText("POST /orders").first().waitFor();
  await p.waitForTimeout(400);
  await frame(1800);

  await click(rail("APIs"));
  await caption("APIs");
  await frame(700);
  await click(p.locator("button.flex-1:visible", { hasText: "Shop API" }).last(), { settle: 900 });
  const list = p.getByText("List orders", { exact: true }).first();
  if (!(await list.isVisible())) await click(p.getByText("Orders", { exact: true }).first());
  await click(list, { settle: 700 });
  await click(p.getByRole("button", { name: "Send", exact: true }), { settle: 900 });
  await frame(1800);

  await click(rail("Dashboards"));
  await caption("Dashboards");
  await frame(500);
  await click(p.getByText("Shop production").first());
  await p.getByRole("article", { name: "Orders today" }).getByText("3,182").waitFor();
  await p.waitForTimeout(700);
  await frame(2000);

  await click(rail("AI agents"));
  await caption("AI agents");
  await frame(1800);
  await p.evaluate(() => globalThis.__mock.mcp.ask({}));
  await p.getByRole("dialog").waitFor();
  await p.waitForTimeout(400);
  await frame(1400);
  await click(p.getByRole("dialog").getByRole("button", { name: "Allow", exact: true }));
  await frame(1200);

  await click(p.locator("aside").getByText("office-pc", { exact: true }), { button: "right" });
  await caption("Remote access");
  await frame(300);
  await click(p.getByRole("menuitem", { name: /^edit/i }));
  await p.getByRole("dialog").waitFor();
  await frame(1800);
  await click(p.getByRole("dialog").getByRole("button", { name: "Cancel" }));

  await click(rail("Keys"));
  await caption("Keys");
  await frame(1800);

  await click(rail("Notes"));
  await caption("Notes");
  await click(p.getByRole("treeitem", { name: "Database primary", exact: true }), { settle: 900 });
  await frame(1600);
  await click(p.getByRole("treeitem", { name: "Infrastructure map", exact: true }), { settle: 1200 });
  await frame(2000);

  // The last frame is named twice: ffmpeg ignores the time of the last one.
  const steps = frames.map(({ file, ms }) => `file '${file}'\nduration ${ms / 1000}`).join("\n");
  writeFileSync(join(dir, "list.txt"), `${steps}\nfile '${frames.at(-1).file}'\n`);
  execFileSync("ffmpeg", [
    "-v", "error", "-y", "-f", "concat", "-i", "list.txt",
    "-filter_complex", "split[a][b];[a]palettegen=stats_mode=full[p];[b][p]paletteuse=dither=none:diff_mode=rectangle",
    "-fps_mode", "vfr", "-loop", "0", OUT,
  ], { cwd: dir, stdio: "inherit" });
  console.log(`${OUT}: ${frames.length} frames, ${(frames.reduce((sum, f) => sum + f.ms, 0) / 1000).toFixed(1)} s`);
} finally {
  await browser.close();
  if (process.env.TOUR_KEEP) console.log(dir);
  else rmSync(dir, { recursive: true, force: true });
}
if (problems.length) {
  console.log([...new Set(problems)].join("\n"));
  process.exitCode = 1;
}
