/**
 * End to end of the notes on the real app (WebView2 + core). Windows only; needs no service. The executable has its own
 * identifier and debugging port, so that it runs next to an installed Portopus:
 *   pnpm tauri build --no-bundle --config dev/e2e-notes.conf.json
 * Usage: node dev/e2e-notes.mjs <path to portopus.exe>. SHOTS_DIR=folder keeps screenshots.
 * Uses disposable data folders and a made-up Obsidian vault; does not touch the data of the installed apps.
 */
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { deflateSync } from "node:zlib";
import { chromium } from "playwright-core";

const exe = process.argv[2];
assert(exe, "give the path to the executable");
const CDP = "http://127.0.0.1:9379";
const PASSWORD = "test master password";
const dir = mkdtempSync(join(tmpdir(), "portopus-e2e-notes-"));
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
/** Command that reports progress through a channel. */
const job = (cmd, args) =>
  page.evaluate(
    ([c, a]) => {
      const T = globalThis.__TAURI_INTERNALS__;
      return T.invoke(c, { ...a, opId: "e2e", channel: `__CHANNEL__:${T.transformCallback(() => undefined)}` });
    },
    [cmd, args],
  );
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
  await page.keyboard.press("Enter");
  await eventually("unlocked", async () => (await ipc("vault_status")).state === "unlocked");
}
const tree = async () => ipc("notes_tree", { notebookId: (await ipc("notebook_list"))[0].id });
const noteId = async (path) => (await tree()).notes.find((n) => n.path === path && !n.trashedAt)?.id;
const body = async (path) => (await ipc("note_get", { id: await noteId(path) })).body;
const showNotes = async () => {
  if (!(await page.getByRole("tree", { name: "Notes and folders" }).isVisible())) await page.getByRole("navigation").first().getByRole("button", { name: "Notes", exact: true }).click();
};
/** Opens by the quick switcher. */
async function open(name) {
  await page.keyboard.press("Control+Shift+O");
  await page.keyboard.type(name);
  await page.getByRole("option", { name }).first().waitFor();
  await page.keyboard.press("Enter");
  await page.getByRole("region", { name, exact: true }).or(page.locator(`section[aria-label="${name}"]`)).first().waitFor();
}

/** 8x8 PNG, without a library. */
function png() {
  const crc = (b) => {
    let c = ~0;
    for (const x of b) {
      c ^= x;
      for (let k = 0; k < 8; k++) c = c & 1 ? (c >>> 1) ^ 0xedb88320 : c >>> 1;
    }
    return ~c >>> 0;
  };
  const chunk = (type, data) => {
    const all = Buffer.concat([Buffer.from(type), data]);
    const out = Buffer.alloc(all.length + 8);
    out.writeUInt32BE(data.length, 0);
    all.copy(out, 4);
    out.writeUInt32BE(crc(all), all.length + 4);
    return out;
  };
  const head = Buffer.from([0, 0, 0, 8, 0, 0, 0, 8, 8, 2, 0, 0, 0]);
  const rows = Buffer.concat(Array.from({ length: 8 }, () => Buffer.concat([Buffer.from([0]), Buffer.alloc(24, 0x5a)])));
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", head), chunk("IDAT", deflateSync(rows)), chunk("IEND", Buffer.alloc(0))]);
}
const vault = join(dir, "vault");
const FILES = {
  ".obsidian/app.json": JSON.stringify({ attachmentFolderPath: "./files" }),
  ".obsidian/daily-notes.json": JSON.stringify({ folder: "Daily", format: "YYYY-MM-DD" }),
  "Index.md": "---\ntags: [home]\nowner: Ana\n---\n# Index\r\n\r\nSee [[Web server]] and [[Projetos/Migração|the migration]].\r\n",
  "Servers/Web server.md": "# Web server\n\nThe **main** machine. #infra\n\n- [ ] renew certificate\n\n![[files/logo.png]]\n\n```bash\nuptime\n```\n",
  "Servers/files/logo.png": png(),
  "Projetos/Migração.md": "# Migração\n\n$$\\int_0^1 x^2 dx$$\n\n```mermaid\nflowchart LR\n A[Old] --> B[New]\n```\n\nBack to [[Index]]. ✅\n",
  "Board.canvas": '{\n\t"nodes":[\n\t\t{"id":"a1","type":"text","text":"Hello","x":0,"y":0,"width":240,"height":80},\n\t\t{"id":"a2","type":"file","file":"Servers/Web server.md","x":320,"y":0,"width":300,"height":200}\n\t],\n\t"edges":[\n\t\t{"id":"e1","fromNode":"a1","fromSide":"right","toNode":"a2","toSide":"left"}\n\t]\n}',
  "All.base": "views:\n  - type: table\n    name: Everything\n    order:\n      - file.name\n      - owner\n",
};
for (const [name, data] of Object.entries(FILES)) {
  mkdirSync(dirname(join(vault, name)), { recursive: true });
  writeFileSync(join(vault, name), data);
}
const exported = join(dir, "exported");
const cloud = join(dir, "cloud");
const same = (root, except = []) => {
  for (const [name, data] of Object.entries(FILES)) {
    if (name.startsWith(".obsidian") || except.includes(name)) continue;
    assert(readFileSync(join(root, name)).equals(Buffer.from(data)), `${name} differs`);
  }
};

const steps = {
  async "a vault from Obsidian comes in and goes out identical"() {
    app = await launch("a");
    page = app.page;
    await create();
    const preview = await ipc("obsidian_preview", { path: vault, notebookId: null, opId: "e2e" });
    assert.deepEqual([preview.notes, preview.canvases, preview.bases, preview.files], [3, 1, 1, 1]);
    const report = await job("obsidian_import", { options: { path: vault, notebookId: null, name: "Imported", conflict: "skip", attachments: true, settings: true } });
    assert.equal(report.notes, 5);
    mkdirSync(exported);
    await job("notes_export", { notebookId: report.notebookId, path: exported });
    same(exported);
  },
  async "the tree and the links appear"() {
    await showNotes();
    await page.getByRole("treeitem", { name: /Index/ }).first().waitFor();
    const links = await ipc("note_links", { id: await noteId("Servers/Web server") });
    assert.equal(links.backlinks.length, 2, "from the index and from the canvas");
    await shot("tree");
  },
  async "typing saves by itself, and the image is drawn"() {
    await open("Web server");
    const line = page.locator(".cm-line", { hasText: "machine" });
    await line.click();
    await page.keyboard.press("End");
    await page.keyboard.type(" Typed ção.");
    await eventually("saved", async () => (await body("Servers/Web server")).includes("Typed ção."));
    await eventually("image", () => page.evaluate(() => [...document.querySelectorAll("img")].some((i) => i.src.startsWith("blob:") && i.naturalWidth === 8)));
    await page.getByRole("checkbox").first().click();
    await eventually("task", async () => (await body("Servers/Web server")).includes("- [x] renew"));
    await shot("note");
  },
  async "Mermaid and KaTeX work in WebView2, with the production CSP"() {
    await open("Migração");
    await page.locator(".katex").first().waitFor();
    await eventually("diagram", () => page.evaluate(() => [...document.querySelectorAll(".md-diagram [role=img]")].some((box) => {
      // Drawn inside a shadow root, which a search from the document does not enter.
      const svg = box.shadowRoot?.querySelector("svg");
      return /Old[^]*New/.test(svg?.textContent ?? "") && svg.getBoundingClientRect().width > 40;
    })));
    await shot("diagram");
  },
  async "rename rewrites the links, also in the canvas"() {
    const id = await noteId("Servers/Web server");
    assert.equal(await ipc("notes_rename", { item: { type: "note", id }, name: "Web 01", updateLinks: true }), 2);
    assert.match(await body("Index"), /\[\[Web 01\]\]/);
    assert.match(await body("Board"), /"file":"Servers\/Web 01\.md"/);
  },
  async "search, base, graph and canvas answer"() {
    const notebookId = (await ipc("notebook_list"))[0].id;
    const found = await ipc("notes_search", { notebookId, query: "tag:infra typed", limit: 10 });
    assert.equal(found.length, 1);
    const base = await ipc("notes_base_query", { notebookId, source: FILES["All.base"], view: null, context: null, offsetMinutes: 0 });
    assert.equal(base.columns.length, 2);
    const graph = await ipc("notes_graph", { notebookId, options: { center: null, depth: 1, tags: true, files: true, unresolved: true, orphans: true, query: "" } });
    assert(graph.nodes.length >= 6 && graph.edges.length >= 4);
    await open("Board");
    await page.getByText("Hello", { exact: true }).first().waitFor();
    await shot("canvas");
    await open("All");
    await page.getByText("Ana").first().waitFor();
    await shot("base");
    await page.keyboard.press("Control+Alt+G");
    await sleep(1500);
    await shot("graph");
  },
  async "an attachment sent as bytes comes back equal"() {
    const notebookId = (await ipc("notebook_list"))[0].id;
    const size = 5_000_003;
    const r = await page.evaluate(
      async ([n, s]) => {
        const T = globalThis.__TAURI_INTERNALS__;
        const data = new Uint8Array(s).map((_, i) => (i * 31) & 255);
        const file = await T.invoke("note_file_add", data, { headers: { "x-notebook": n, "x-name": encodeURIComponent("relatório ção.bin") } });
        const back = new Uint8Array(await T.invoke("note_file_read", { id: file.id }));
        return { name: file.name, size: back.length, same: back.every((b, i) => b === data[i]) };
      },
      [notebookId, size],
    );
    assert.deepEqual(r, { name: "relatório ção.bin", size, same: true });
  },
  async "locking hides the notes and unlocking brings the pending text"() {
    await open("Index");
    await page.locator(".cm-line", { hasText: "See" }).click();
    await page.keyboard.press("End");
    await page.keyboard.type(" Before locking.");
    await page.keyboard.press("Control+Shift+X");
    await page.locator("input[type=password]").first().waitFor();
    await assert.rejects(ipc("notebook_list"), { code: "vaultLocked" });
    assert.equal(await page.getByText("Before locking").count(), 0);
    await unlock();
    await eventually("saved", async () => (await body("Index")).includes("Before locking."));
  },
  async "closing the window saves what was just typed"() {
    await open("Index");
    await page.locator(".cm-line", { hasText: "See" }).click();
    await page.keyboard.press("End");
    await page.keyboard.type(" Last words.");
    assert(await quit(), "the window closes by itself");
    app = await launch("a");
    page = app.page;
    await unlock();
    assert.match(await body("Index"), /Last words\./);
    assert.match(await body("Index"), /\r\n/, "keeps the line endings");
  },
  async "the database does not have the texts in the clear"() {
    const data = join(dir, "a", "data");
    for (const f of readdirSync(data).filter((n) => n.startsWith("hostdeck.db"))) {
      const raw = readFileSync(join(data, f));
      for (const word of ["Last words", "renew certificate", "Web 01", "Migra"]) assert(!raw.includes(word), `${f} has "${word}"`);
    }
  },
  async "another device receives notes and attachments through the sync"() {
    mkdirSync(cloud);
    await ipc("sync_configure", { config: { type: "folder", path: cloud }, migrate: false });
    await ipc("sync_now");
    const mine = await tree();
    assert(await quit());
    app = await launch("b");
    page = app.page;
    await create();
    await ipc("sync_join", { config: { type: "folder", path: cloud }, password: PASSWORD });
    await ipc("sync_now");
    await eventually("notes", async () => (await tree()).notes.length === mine.notes.length);
    assert.match(await body("Index"), /Last words\./);
    const big = (await tree()).files.find((f) => f.name === "relatório ção.bin");
    const size = await page.evaluate(async (id) => (await globalThis.__TAURI_INTERNALS__.invoke("note_file_read", { id })).byteLength, big.id);
    assert.equal(size, 5_000_003);
    await showNotes();
    await page.getByRole("treeitem", { name: /Index/ }).first().waitFor();
  },
  async "the backup brings everything back in a new vault"() {
    const path = join(dir, "backup.hdbk");
    await ipc("backup_export", { path, password: "another password" });
    assert(await quit());
    app = await launch("c");
    page = app.page;
    await create();
    await ipc("backup_import", { path, password: "another password" });
    await eventually("notes", async () => (await tree()).notes.length >= 5);
    const logo = (await tree()).files.find((f) => f.name === "logo.png");
    const bytes = await page.evaluate(async (id) => [...new Uint8Array(await globalThis.__TAURI_INTERNALS__.invoke("note_file_read", { id }))], logo.id);
    assert(Buffer.from(bytes).equals(FILES["Servers/files/logo.png"]));
  },
};

let failed = 0;
for (const [name, step] of Object.entries(steps)) {
  const t = Date.now();
  try {
    await step();
    console.log(`ok     ${name} (${Date.now() - t} ms)`);
  } catch (e) {
    failed++;
    console.log(`FAILED ${name}\n       ${String(e.message).split("\n").slice(0, 8).join("\n       ")}`);
    await page?.screenshot({ path: join(process.env.SHOTS_DIR ?? tmpdir(), `notes-e2e-failure-${failed}.png`) }).catch(() => undefined);
  }
}
for (const p of new Set(problems)) console.log(`page warning: ${p.slice(0, 300)}`);
if (app) await quit();
await sleep(500);
rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
console.log(failed ? `${failed} step(s) failed` : "all passed");
process.exit(failed ? 1 : 0);
