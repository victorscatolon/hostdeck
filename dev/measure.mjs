/** Mede rolagem da grade com 100 mil linhas, vazão do terminal e trabalho em repouso (build do simulador). */
import { chromium } from "playwright-core";

const BASE = process.env.MOCK_URL ?? "http://127.0.0.1:1422/";
// Com janela visível, a GPU e o vsync são os reais; em headless o desenho é por software.
const headless = process.env.HEADED !== "1";
const browser = await chromium.launch({ channel: process.env.BROWSER ?? "chrome", headless, args: headless ? ["--enable-unsafe-swiftshader"] : [] });
const page = await browser.newPage({ viewport: { width: 1600, height: 950 } });
const cdp = await page.context().newCDPSession(page);
await cdp.send("Performance.enable");
const metrics = async () => Object.fromEntries((await cdp.send("Performance.getMetrics")).metrics.map((m) => [m.name, m.value]));

await page.goto(`${BASE}?all`);
await page.locator("article", { hasText: "db-primary" }).first().getByRole("button", { name: /banco|database/i }).click();
await page.locator(".cm-content").first().click();
await page.keyboard.type("SELECT * FROM eventos");
await page.keyboard.press("Escape");
const t0 = Date.now();
await page.keyboard.press("Control+Enter");
await page.waitForFunction(() => document.querySelector("[role=grid]")?.getAttribute("aria-rowcount") === "100001", null, { timeout: 60_000 });
console.log(`100 mil linhas carregadas em ${Date.now() - t0} ms`);
await page.waitForTimeout(1000);

const scroll = (pixels) =>
  page.evaluate(async (step) => {
    const el = [...document.querySelectorAll("[role=grid], [role=grid] *, div")].find((e) => e.scrollHeight > 2_000_000);
    const gaps = [];
    let last = performance.now();
    const start = last;
    el.scrollTop = 0;
    while (performance.now() - start < 4000) {
      el.scrollTop += step;
      await new Promise(requestAnimationFrame);
      const now = performance.now();
      gaps.push(now - last);
      last = now;
    }
    gaps.sort((a, b) => a - b);
    return { fps: (gaps.length / (last - start)) * 1000, median: gaps[gaps.length >> 1], p95: gaps[Math.floor(gaps.length * 0.95)], p99: gaps[Math.floor(gaps.length * 0.99)], worst: gaps.at(-1), over20: gaps.filter((g) => g > 20).length, frames: gaps.length };
  }, pixels);
for (const step of [60, 1500, 9000]) {
  const before = await metrics();
  const r = await scroll(step);
  const after = await metrics();
  const cpu = ((after.TaskDuration - before.TaskDuration) * 1000) / r.frames;
  console.log(`rolagem ${step} px/quadro: ${r.fps.toFixed(1)} fps, mediana ${r.median.toFixed(1)}, p95 ${r.p95.toFixed(1)}, p99 ${r.p99.toFixed(1)}, pior ${r.worst.toFixed(1)} ms, ${r.over20}/${r.frames} acima de 20 ms, thread principal ${cpu.toFixed(2)} ms/quadro`);
}

const sort = await page.evaluate(async () => {
  const cv = document.querySelector("[role=grid] canvas") ?? document.querySelector("canvas");
  const r = cv.getBoundingClientRect();
  const at = { clientX: r.x + 80, clientY: r.y + 12, bubbles: true, pointerId: 1, button: 0, isPrimary: true };
  const t = performance.now();
  const el = document.elementFromPoint(at.clientX, at.clientY);
  el.dispatchEvent(new PointerEvent("pointerdown", { ...at, buttons: 1 }));
  el.dispatchEvent(new PointerEvent("pointerup", at));
  el.dispatchEvent(new MouseEvent("click", at));
  await new Promise(requestAnimationFrame);
  await new Promise(requestAnimationFrame);
  return performance.now() - t;
});
console.log(`ordenar 100 mil BIGINT pelo cabeçalho: ${sort.toFixed(0)} ms`);

// Repouso: com terminal, grade e túneis abertos, nada deve rodar.
await page.getByRole("tab", { name: "Deck" }).or(page.getByText("Deck", { exact: true })).first().click();
await page.locator("article", { hasText: "web-01" }).first().getByRole("button", { name: /terminal/i }).click();
await page.locator("[data-renderer]").first().waitFor();
await page.waitForTimeout(2500);
await page.evaluate(() => {
  globalThis.__raf = 0;
  const raf = globalThis.requestAnimationFrame;
  globalThis.requestAnimationFrame = (f) => (globalThis.__raf++, raf(f));
});
const calls = await page.evaluate(() => globalThis.__mock.calls.length);
const idle0 = await metrics();
await page.waitForTimeout(10_000);
const idle1 = await metrics();
console.log(`repouso 10 s: ${((idle1.TaskDuration - idle0.TaskDuration) * 1000).toFixed(1)} ms de thread principal, ${await page.evaluate(() => globalThis.__raf)} rAF, ${(await page.evaluate(() => globalThis.__mock.calls.length)) - calls} chamadas IPC`);
console.log(`heap JS: ${(idle1.JSHeapUsedSize / 1048576).toFixed(1)} MB com 100 mil linhas carregadas`);
await browser.close();
