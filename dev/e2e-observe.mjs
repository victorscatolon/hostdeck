/**
 * End to end of the dashboards on the real app (WebView2 + core), against `ssh`, `postgres`, `prometheus`, `grafana`, `loki` and
 * `alertmanager` of `docker/compose.yml`. Windows only. The executable is the one of `dev/e2e.mjs`:
 *   pnpm tauri build --no-bundle --config dev/e2e.conf.json
 * Usage: node dev/e2e-observe.mjs <path to hostdeck.exe>. Variables: HOSTDECK_TEST_SSH_PORT, SHOTS_DIR=folder (keeps screenshots).
 * Uses a disposable data folder; does not touch the data of the installed app.
 */
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright-core";

const exe = process.argv[2];
assert(exe, "give the path to the executable");
const CDP = "http://127.0.0.1:9377";
const SSH_PORT = Number(process.env.HOSTDECK_TEST_SSH_PORT ?? 42022);
const PASSWORD = "test master password";
const GRAFANA = "http://127.0.0.1:43000";
const LOKI = "http://127.0.0.1:43100";
const tag = Date.now().toString(36);
const dir = mkdtempSync(join(tmpdir(), "hostdeck-e2e-observe-"));
const shots = process.env.SHOTS_DIR ?? join(dir, "shots");
mkdirSync(shots, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
assert(!(await fetch(`${CDP}/json/version`).catch(() => null)), "the debugging port is in use by another program");

const child = spawn(exe, [], {
  env: { ...process.env, HOSTDECK_DATA_DIR: join(dir, "data"), WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview"), HOSTDECK_LOG: "warn" },
  stdio: ["ignore", "inherit", "inherit"],
});
let browser;
let page;
for (const end = Date.now() + 40_000; !page; await sleep(100)) {
  assert(child.exitCode === null, `the app exited with code ${child.exitCode}`);
  assert(Date.now() < end, "the app did not open");
  browser = await chromium.connectOverCDP(CDP, { timeout: 2000 }).catch(() => null);
  page = browser?.contexts()[0]?.pages()[0];
}
page.setDefaultTimeout(15_000);
const problems = [];
page.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));
page.on("console", (m) => m.type() === "error" && problems.push(`console: ${m.text()}`));

const ipc = (cmd, args = {}) =>
  page.evaluate(([c, a]) => globalThis.__TAURI_INTERNALS__.invoke(c, a).then((ok) => ({ ok }), (error) => ({ error })), [cmd, args]).then((r) => {
    if (r.error) throw Object.assign(new Error(`${cmd}: ${JSON.stringify(r.error)}`), r.error);
    return r.ok;
  });
const save = (kind, value) => ipc("entity_save", { kind, value });
const secret = (value) => ipc("secret_set", { id: null, value });
const eventually = async (what, check, ms = 20_000) => {
  const end = Date.now() + ms;
  let last;
  while (Date.now() < end) {
    try {
      const v = await check();
      if (v) return v;
    } catch (e) {
      last = e;
    }
    await sleep(200);
  }
  throw new Error(`did not happen: ${what}${last ? ` (${last.message})` : ""}`);
};
const shot = (name) => page.screenshot({ path: join(shots, `${name}.png`) });
const dialog = () => page.getByRole("dialog").last();
/** Chooses in a list that opens. */
const pick = async (label, option) => {
  await dialog().getByLabel(label, { exact: true }).first().click();
  await page.getByRole("option", { name: option }).first().click();
};
const nav = (name) => page.getByRole("navigation").first().getByRole("button", { name, exact: true }).click();
/** What is hidden, such as the other tabs, is not in the text. */
const pane = () => page.locator("body");

const source = (name, kind, extra) => ({
  id: "", name, kind, url: "", hostId: null, username: "", secretId: null, caCertPath: null, allowPlainHttp: false, environment: "none",
  options: { region: "", accountId: "", projectId: "", subscriptionId: "", workspaceId: "", profile: "", orgId: "", jsonPath: "" },
  ...extra,
});
const query = (signal, extra) => ({ signal, expression: "", preset: "", dataSource: "", filters: { service: "", environment: "", text: "", onlyErrors: false, traceId: "" }, ...extra });
const range = (minutes) => ({ fromMs: Date.now() - minutes * 60_000, toMs: Date.now() });
const ask = (ref, q, minutes = 15) => {
  return ipc("observe_query", { request: { source: ref, query: q, range: range(minutes), maxPoints: 100, limit: 100 }, connect: true, opId: `q${Math.random()}` });
};

const grafanaApi = async (path, body) => {
  const r = await fetch(`${GRAFANA}/api/${path}`, { method: "POST", headers: { "content-type": "application/json", authorization: `Basic ${btoa("admin:hostdeck-test")}` }, body: JSON.stringify(body) });
  assert(r.ok, `Grafana answered ${r.status}`);
  return r.json();
};

const ctx = {};
const steps = {
  async "vault and a real host"() {
    const fields = page.locator("input[type=password]");
    await fields.nth(0).fill(PASSWORD);
    await fields.nth(1).fill(PASSWORD);
    await page.keyboard.press("Enter");
    await page.locator("[data-test=kit]").waitFor();
    await page.getByRole("checkbox").first().click();
    await page.getByRole("button", { name: "Continue" }).click();
    const key = await secret(readFileSync(new URL("../docker/sshd/id_test", import.meta.url), "utf8"));
    ctx.host = await save("host", {
      id: "", name: "srv-observe", protocol: "ssh", address: "127.0.0.1", port: SSH_PORT, groupId: null, tags: [], color: null, favorite: false, environment: "production", identityId: null, username: "deck",
      auth: { methods: ["privateKey"], passwordSecretId: null, keySecretId: key, keyPath: null, passphraseSecretId: null }, jumpHostIds: [], keepaliveSecs: 30, autoReconnect: true, startupCommand: null, notes: "",
    });
    ctx.db = await save("dbConnection", {
      id: "", name: "pg-observe", driver: "postgres", hostId: null, address: "127.0.0.1", port: 45432, username: "deck", passwordSecretId: await secret("deck-test"), database: "hostdeck", filePath: null, tls: "preferred", caCertPath: null,
      readOnly: false, environment: "none", color: null, favorite: false, tags: [],
    });
    const summary = page.locator("article", { hasText: "srv-observe" });
    await summary.waitFor();
    assert.equal(await ipc("observe_host_summary", { hostId: ctx.host.id }), null, "a summary must not open a connection");
    assert.equal((await ipc("ssh_connections")).filter((c) => c.state.state === "connected").length, 0);
  },
  async "source: Prometheus only reachable through the SSH host"() {
    await nav("Dashboards");
    await page.getByRole("button", { name: "Add source" }).first().click();
    await dialog().getByRole("button", { name: /^Prometheus/ }).click();
    await dialog().getByLabel("Name", { exact: true }).fill("prom-inside");
    await dialog().getByLabel("Address", { exact: true }).fill("http://prometheus:9090");
    await pick("Connect through", /srv-observe/);
    await dialog().getByRole("button", { name: "Test connection" }).click();
    // The key of the server is confirmed as in any connection.
    const trust = page.getByRole("dialog").filter({ hasText: "SHA256:" });
    await trust.waitFor();
    await trust.locator(".btn-primary").click();
    await page.getByText(/Prometheus 3\./).waitFor();
    await shot("01-source");
    await dialog().getByRole("button", { name: "Save", exact: true }).click();
    await page.getByRole("dialog").waitFor({ state: "detached" });
    ctx.prom = (await ipc("entity_list", { kind: "observeSource" })).find((s) => s.name === "prom-inside");
    assert.equal(ctx.prom.hostId, ctx.host.id);
  },
  async "sources: Grafana with a Viewer token, Loki, Alertmanager and an HTTP check"() {
    const account = await grafanaApi("serviceaccounts", { name: `e2e-${tag}`, role: "Viewer" });
    ctx.token = (await grafanaApi(`serviceaccounts/${account.id}/tokens`, { name: `e2e-${tag}` })).key;
    ctx.grafana = await save("observeSource", source("graf", "grafana", { url: GRAFANA, secretId: await secret(ctx.token), environment: "production" }));
    ctx.loki = await save("observeSource", source("logs", "loki", { url: LOKI }));
    ctx.alerts = await save("observeSource", source("alerts", "alertmanager", { url: "http://127.0.0.1:49093" }));
    ctx.check = await save("observeSource", source("check", "httpCheck", { url: `${GRAFANA}/api/health` }));
    ctx.broken = await save("observeSource", source("broken", "prometheus", { url: "http://127.0.0.1:49999" }));
    const at = (n) => String((BigInt(Date.now()) - 20_000n) * 1_000_000n + BigInt(n));
    const trace = "0af7651916cd43dd8448eb211c80319c";
    const sent = await fetch(`${LOKI}/loki/api/v1/push`, {
      method: "POST", headers: { "content-type": "application/json" },
      body: JSON.stringify({ streams: [{ stream: { service_name: `shop-${tag}` }, values: [[at(1), "level=info msg=\"order <b>42</b> created\""], [at(2), "level=error msg=\"payment gateway refused\"", { trace_id: trace }]] }] }),
    });
    assert(sent.ok);
    for (const s of [ctx.grafana, ctx.loki, ctx.alerts, ctx.check]) assert((await ipc("observe_test", { source: s, secret: null, opId: "t" })).description, s.name);
  },
  async "dashboard: host template made by hand in the interface"() {
    await page.getByRole("button", { name: "New dashboard" }).first().click();
    await dialog().getByText("CPU, memory, disk, network and containers, over SSH").click();
    await pick("SSH host", /srv-observe/);
    await dialog().getByRole("button", { name: "Create dashboard" }).click();
    await page.getByRole("dialog").waitFor({ state: "detached" });
    await eventually("the numbers of the host", async () => /CPU[\s\S]*\d%/.test(await pane().innerText()) && /Memory[\s\S]*\d%/.test(await pane().innerText()));
    await eventually("charts drawn", async () => (await page.locator("canvas:visible").count()) >= 3);
    await shot("02-host");
  },
  async "dashboard: health of a real database"() {
    await nav("Dashboards");
    await page.getByRole("button", { name: "New dashboard" }).first().click();
    await dialog().getByText("Connections, slow queries, locks and size").click();
    await pick("Database", /pg-observe/);
    await dialog().getByRole("button", { name: "Create dashboard" }).click();
    await page.getByRole("dialog").waitFor({ state: "detached" });
    await eventually("the size of the database", async () => /Size of the database\s+[\d.,]+ [KMG]B/.test(await pane().innerText()));
    await shot("03-database");
  },
  async "dashboard: seven kinds of source together, and one that is down"() {
    ctx.board = await save("dashboard", { id: "", name: "mixed", favorite: false, rangeMinutes: 15, refreshSecs: 0, variables: [{ name: "service", value: `shop-${tag}`, choices: [] }] });
    const S = (s) => ({ type: "source", sourceId: s.id });
    const add = (title, kind, src, q, x, y, w = 3, h = 2) => save("widget", { id: "", dashboardId: ctx.board.id, title, kind, source: src, sourceHint: "", query: q, hostId: null, needsReview: false, place: { x, y, w, h } });
    await add("up by ssh", "series", S(ctx.prom), query("metrics", { expression: "up" }), 0, 0, 4, 3);
    await add("series in grafana", "number", S(ctx.grafana), query("metrics", { expression: "sum(up)", dataSource: "prom" }), 4, 0);
    await add("one plus one", "number", { type: "database", connectionId: ctx.db.id }, query("metrics", { expression: "select 1 + 1234 as total" }), 7, 0);
    await add("is it up", "number", S(ctx.check), query("metrics", { preset: "status" }), 0, 3);
    await add("cpu of the host", "number", { type: "host", hostId: ctx.host.id }, query("metrics", { preset: "cpu" }), 3, 3);
    await add("firing", "alerts", S(ctx.alerts), query("alerts"), 6, 3, 6, 3);
    const logs = query("logs");
    logs.filters.service = "$service";
    await add("shop logs", "logs", S(ctx.loki), logs, 0, 6, 8, 3);
    await add("broken one", "number", S(ctx.broken), query("metrics", { expression: "up" }), 8, 6, 4, 3);
    await nav("Dashboards");
    await page.getByText("mixed", { exact: true }).first().click();
    const text = () => pane().innerText();
    await eventually("the SQL", async () => /1[.,]235/.test(await text()));
    await eventually("the log with HTML shown as text", async () => /order <b>42<\/b> created/.test(await text()));
    await eventually("the check", async () => /is it up[\s\S]{0,40}Up/.test(await text()));
    await eventually("the broken one says so", async () => /broken one[\s\S]*Try again/.test(await text()));
    await eventually("a chart through the tunnel", async () => (await page.locator("canvas:visible").count()) >= 1);
    await shot("04-mixed");
  },
  async "deck: the connected host shows its use"() {
    await nav("Deck");
    await eventually("the summary", async () => /CPU\s+\d+%[\s\S]*Memory\s+\d+%[\s\S]*Disk\s+\d+%/.test(await page.locator("article", { hasText: "srv-observe" }).innerText()));
    await shot("05-deck");
  },
  async "palette: finds a dashboard of Grafana by name"() {
    await page.keyboard.press("Control+K");
    await page.keyboard.type("hostdeck te");
    await eventually("the result", async () => /Hostdeck test[\s\S]*graf/.test(await dialog().innerText()));
    await shot("06-palette");
    await page.keyboard.press("Escape");
  },
  async "explore: searches the logs and saves them as a widget"() {
    await page.keyboard.press("Control+K");
    await page.keyboard.type("payment gateway");
    await page.getByText(/in the logs/).first().click();
    const text = () => pane().innerText();
    const chooser = page.getByRole("button", { name: "logs", exact: false }).filter({ hasText: /^logs/ });
    await eventually("the place to search", async () => (await chooser.count()) > 0 || /payment gateway refused/.test(await text()));
    if (!/payment gateway refused/.test(await text())) await chooser.first().click();
    await eventually("the line", async () => /payment gateway refused/.test(await text()));
    await shot("07-explore");
    await page.getByRole("button", { name: "Save as widget" }).click();
    await pick("Dashboard", "mixed");
    await dialog().getByLabel("Title", { exact: true }).fill("saved from explore");
    await dialog().getByRole("button", { name: "Save", exact: true }).click();
    await page.getByRole("dialog").waitFor({ state: "detached" });
    const saved = (await ipc("entity_list", { kind: "widget" })).find((w) => w.title === "saved from explore");
    assert.equal(saved.dashboardId, ctx.board.id);
    assert.equal(saved.query.filters.text, "payment gateway");
  },
  async "export has no secret or address, and an imported query waits for the user"() {
    const file = join(dir, "mixed.json");
    await ipc("dashboard_export", { id: ctx.board.id, path: file });
    const text = readFileSync(file, "utf8");
    for (const hidden of [ctx.token, "127.0.0.1", "prometheus:9090", ctx.host.id, ctx.prom.id, "srv-observe"]) assert(!text.includes(hidden), `the file has ${hidden}`);
    const back = await ipc("dashboard_import", { path: file });
    const widgets = (await ipc("entity_list", { kind: "widget" })).filter((w) => w.dashboardId === back.id);
    assert.equal(widgets.length, 9);
    assert(widgets.every((w) => w.source === null));
    assert(widgets.filter((w) => w.query.expression).every((w) => w.needsReview));
  },
  async "a widget can only read, and no answer has the token"() {
    await assert.rejects(ask({ type: "database", connectionId: ctx.db.id }, query("metrics", { expression: `create table observe_${tag} (a int)` })), (e) => ["readOnly", "database"].includes(e.code));
    const seen = JSON.stringify([await ipc("entity_list", { kind: "observeSource" }), await ask({ type: "source", sourceId: ctx.grafana.id }, query("metrics", { expression: "up", dataSource: "prom" }))]);
    assert(!seen.includes(ctx.token));
  },
  async "without the SSH connection, the refresh does not open another"() {
    await ipc("ssh_disconnect", { hostId: ctx.host.id });
    await assert.rejects(ipc("observe_query", { request: { source: { type: "source", sourceId: ctx.prom.id }, query: query("metrics", { expression: "up" }), range: range(5), maxPoints: 10, limit: 10 }, connect: false, opId: "x" }));
    await sleep(1500);
    assert(!(await ipc("ssh_connections")).some((c) => c.hostId === ctx.host.id && c.state.state === "connected"));
  },
  async "locking hides the dashboards and refuses queries"() {
    await ipc("vault_lock");
    await page.locator("input[type=password]").first().waitFor();
    assert.equal(await page.locator("canvas:visible").count(), 0);
    await assert.rejects(ask({ type: "source", sourceId: ctx.loki.id }, query("logs")), (e) => e.code === "vaultLocked");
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
    await shot(`failure-${failed}`).catch(() => undefined);
    await page.keyboard.press("Escape").catch(() => undefined);
  }
}
for (const p of new Set(problems)) console.log(`page warning: ${p.slice(0, 300)}`);
await browser.close().catch(() => undefined);
try {
  execFileSync("taskkill", ["/PID", String(child.pid)], { stdio: "ignore" });
} catch {
  /* already gone */
}
for (let i = 0; i < 100 && child.exitCode === null; i++) await sleep(100);
if (child.exitCode === null) child.kill();
await sleep(500);
if (!failed) rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
console.log(failed ? `${failed} step(s) failed; screenshots in ${shots}` : "all passed");
process.exit(failed ? 1 : 0);
