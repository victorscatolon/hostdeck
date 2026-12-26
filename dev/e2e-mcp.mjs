/**
 * End to end of the AI agents on the real app (WebView2 + core): an agent connects through `hostdeck --mcp`, against `ssh`,
 * `postgres` and `prometheus` of `docker/compose.yml`. Windows only. The executable is the one of `dev/e2e.mjs`:
 *   pnpm tauri build --no-bundle --config dev/e2e.conf.json
 * Usage: node dev/e2e-mcp.mjs <path to hostdeck.exe>. Variables: HOSTDECK_TEST_SSH_PORT, SHOTS_DIR=folder (keeps screenshots).
 * Uses a disposable data folder; does not touch the data of the installed app.
 */
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { chromium } from "playwright-core";

const exe = process.argv[2];
assert(exe, "give the path to the executable");
const CDP = "http://127.0.0.1:9377";
const PASSWORD = "test master password";
const dir = mkdtempSync(join(tmpdir(), "hostdeck-e2e-mcp-"));
const data = join(dir, "data");
const shots = process.env.SHOTS_DIR ?? join(dir, "shots");
mkdirSync(shots, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
assert(!(await fetch(`${CDP}/json/version`).catch(() => null)), "the debugging port is in use by another program");

const child = spawn(exe, [], {
  env: { ...process.env, HOSTDECK_DATA_DIR: data, WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview"), HOSTDECK_LOG: "warn" },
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
    if (r.error) throw new Error(`${cmd}: ${JSON.stringify(r.error)}`);
    return r.ok;
  });
const save = (kind, value) => ipc("entity_save", { kind, value });
const secret = (value) => ipc("secret_set", { id: null, value });
const shot = (name) => page.screenshot({ path: join(shots, `${name}.png`) });
const log = () => page.locator("[data-test=agent-log] li");
const dialog = () => page.getByRole("dialog").last();
const access = (name, value) => page.getByRole("radiogroup", { name: `Access to ${name}` }).getByRole("radio", { name: value }).click();

/** What Claude Code and the others do: start the process and talk line by line. */
function agent(name) {
  const process_ = spawn(exe, ["--mcp", data], { stdio: ["pipe", "pipe", "inherit"] });
  const waiting = new Map();
  createInterface({ input: process_.stdout }).on("line", (l) => {
    const m = JSON.parse(l);
    waiting.get(m.id)?.(m);
    waiting.delete(m.id);
  });
  let id = 0;
  const ask = (method, params) =>
    new Promise((resolve, reject) => {
      const own = ++id;
      const timer = setTimeout(() => reject(new Error(`${method} got no answer`)), 40_000);
      waiting.set(own, (m) => (clearTimeout(timer), resolve(m)));
      process_.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: own, method, params })}\n`);
    });
  return {
    start: () => ask("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name, version: "1" } }),
    tools: async () => (await ask("tools/list", {})).result.tools,
    call: async (tool, args = {}) => {
      const { result, error } = await ask("tools/call", { name: tool, arguments: args });
      assert(!error, JSON.stringify(error));
      return { text: result.content[0].text, failed: result.isError };
    },
    close: () => new Promise((r) => (process_.once("exit", r), process_.stdin.end())),
  };
}
const ok = async (call) => {
  const r = await call;
  assert(!r.failed, r.text);
  return r.text;
};
const refused = async (call, text) => {
  const r = await call;
  assert(r.failed && r.text.includes(text), r.text);
};

const bot = agent("e2e-agent");
const steps = {
  async "vault, a host, a database and a source"() {
    const fields = page.locator("input[type=password]");
    await fields.nth(0).fill(PASSWORD);
    await fields.nth(1).fill(PASSWORD);
    await page.keyboard.press("Enter");
    await page.locator("[data-test=kit]").waitFor();
    await page.getByRole("checkbox").first().click();
    await page.getByRole("button", { name: "Continue" }).click();
    const key = await secret(readFileSync(new URL("../docker/sshd/id_test", import.meta.url), "utf8"));
    await save("host", {
      id: "", name: "srv-agents", protocol: "ssh", address: "127.0.0.1", port: Number(process.env.HOSTDECK_TEST_SSH_PORT ?? 42022), groupId: null, tags: [], color: null, favorite: false, environment: "production", identityId: null, username: "deck",
      auth: { methods: ["privateKey"], passwordSecretId: null, keySecretId: key, keyPath: null, passphraseSecretId: null }, jumpHostIds: [], keepaliveSecs: 30, autoReconnect: true, startupCommand: null, notes: "",
    });
    await save("dbConnection", {
      id: "", name: "pg-agents", driver: "postgres", hostId: null, address: "127.0.0.1", port: 45432, username: "deck", passwordSecretId: await secret("deck-test"), database: "hostdeck", filePath: null, tls: "preferred", caCertPath: null,
      readOnly: false, environment: "none", color: null, favorite: false, tags: [],
    });
    await save("observeSource", {
      id: "", name: "metrics", kind: "prometheus", url: "http://127.0.0.1:49090", hostId: null, username: "", secretId: null, caCertPath: null, allowPlainHttp: false, environment: "none",
      options: { region: "", accountId: "", projectId: "", subscriptionId: "", workspaceId: "", profile: "", orgId: "", jsonPath: "" },
    });
    await page.locator("article", { hasText: "srv-agents" }).waitFor();
  },
  async "before starting, the agent is told what to do"() {
    assert.equal((await bot.start()).result.serverInfo.name, "hostdeck");
    assert((await bot.tools()).length > 30);
    const r = await bot.call("list_access");
    assert(r.failed, r.text);
    console.log(`   "${r.text}"`);
  },
  async "choose the access and start"() {
    await page.getByRole("navigation").first().getByRole("button", { name: "AI agents", exact: true }).click();
    await page.getByText("Nothing is allowed yet").waitFor();
    await access("srv-agents", "Read");
    await page.getByRole("tab", { name: "Databases" }).click();
    await access("pg-agents", "Write");
    await page.getByRole("tab", { name: "Monitoring" }).click();
    await access("metrics", "Read");
    await page.getByRole("tab", { name: "Dashboards" }).click();
    await page.getByRole("switch").click();
    await page.getByRole("button", { name: "Start", exact: true }).click();
    await page.getByText("On, at 127.0.0.1:47613").waitFor();
    const list = JSON.parse(await ok(bot.call("list_access")));
    assert.deepEqual([list.hosts[0].access, list.databases[0].access, list.sources[0].name, list.canCreateDashboards], ["read", "write", "metrics", true]);
    await shot("access");
  },
  async "host: the key is accepted in the window, reading runs and writing does not"() {
    const reading = bot.call("run_command", { host: "srv-agents", command: "cat /etc/passwd | head -1" });
    await page.locator("[data-test=fingerprint]").waitFor();
    await dialog().getByRole("button", { name: /accept|trust/i }).click();
    assert.match(await ok(reading), /^root:/);
    await refused(bot.call("run_command", { host: "srv-agents", command: "touch /tmp/x" }), "read-only");
    await log().first().getByText("Not allowed").waitFor();
  },
  async "host: a change in production waits, and the shell stays open"() {
    await page.getByRole("tab", { name: /^Hosts/ }).click();
    await access("srv-agents", "Write");
    await dialog().getByRole("button", { name: "Allow writing" }).click();
    await page.waitForFunction(() => !document.querySelector("[role=dialog]"));
    const denied = bot.call("run_command", { host: "srv-agents", command: "touch /tmp/denied" });
    await dialog().getByText("touch /tmp/denied").waitFor();
    await log().first().getByText("Waiting for you").waitFor();
    await shot("request");
    await dialog().getByRole("button", { name: "Don't allow" }).click();
    await refused(denied, "did not allow");
    const first = bot.call("run_command", { host: "srv-agents", command: "cd /tmp && X=5; ls /tmp/denied" });
    await dialog().getByRole("button", { name: /Always allow/ }).click();
    assert.match(await ok(first), /exit code/);
    assert.equal(await ok(bot.call("run_command", { host: "srv-agents", command: "echo $PWD $X" })), "/tmp 5\n");
  },
  async "database: a query runs alone and SQL waits"() {
    assert.match(await ok(bot.call("query_database", { database: "pg-agents", sql: "SELECT 40+2 AS n" })), /42/);
    await refused(bot.call("query_database", { database: "pg-agents", sql: "CREATE TABLE agents_e2e (id int)" }), "");
    const sql = bot.call("execute_sql", { database: "pg-agents", sql: "CREATE TEMP TABLE agents_e2e AS SELECT 1 AS id; SELECT count(*) FROM agents_e2e" });
    await dialog().getByRole("button", { name: "Allow", exact: true }).click();
    assert.match(await ok(sql), /"count"/);
  },
  async "dashboard: the agent builds one and it opens with data"() {
    const widgets = [
      { title: "Targets up", kind: "series", source: "metrics", expression: "up" },
      { title: "Answer", kind: "number", source: "pg-agents", expression: "SELECT 42 AS n" },
    ];
    const made = bot.call("save_dashboard", { name: "Made by an agent", widgets });
    await dialog().getByText("Targets up").waitFor();
    await dialog().getByRole("button", { name: "Allow", exact: true }).click();
    const { widgets: tried } = JSON.parse(await ok(made));
    assert(tried.every((w) => !w.result.includes("failed")), JSON.stringify(tried));
    await shot("log");
    await page.getByRole("navigation").first().getByRole("button", { name: "Dashboards", exact: true }).click();
    await page.getByText("Made by an agent").filter({ visible: true }).first().click();
    await page.getByText("Targets up").filter({ visible: true }).first().waitFor();
    await page.getByText("42", { exact: true }).filter({ visible: true }).first().waitFor();
    await sleep(800);
    await shot("dashboard");
    await page.getByRole("navigation").first().getByRole("button", { name: "AI agents", exact: true }).click();
  },
  async "locking closes the access, and unlocking gives it back"() {
    await ipc("vault_lock");
    await page.locator("input[type=password]").first().waitFor();
    await refused(bot.call("list_access"), "unlock");
    await page.locator("input[type=password]").first().fill(PASSWORD);
    await page.keyboard.press("Enter");
    await page.getByText("On, at 127.0.0.1:47613").waitFor();
    await ok(bot.call("list_access"));
    const lines = await ipc("mcp_activity");
    await page.waitForFunction((n) => document.querySelectorAll("[data-test=agent-log] li").length === n, lines.length);
  },
  async "stopping ends the access"() {
    await page.getByRole("tab", { name: "Install" }).click();
    await page.getByText("claude mcp add").waitFor();
    await shot("install");
    await page.getByRole("button", { name: "Stop", exact: true }).click();
    await page.getByText("Off", { exact: true }).waitFor();
    assert(!existsSync(join(data, "mcp.json")));
    assert((await bot.call("list_access")).failed);
  },
};

let failed = 0;
try {
  for (const [name, step] of Object.entries(steps)) {
    try {
      await step();
      console.log(`ok ${name}`);
    } catch (e) {
      failed++;
      console.log(`FAILED ${name}\n   ${e.stack.split("\n").slice(0, 8).join("\n   ")}`);
      await shot(`failure-${failed}`).catch(() => undefined);
      // Each step depends on the ones before it.
      break;
    }
  }
  if (problems.length) console.log(`problems in the window:\n   ${problems.join("\n   ")}`);
} finally {
  await bot.close();
  await browser.close().catch(() => undefined);
  if (child.exitCode === null) await new Promise((r) => (child.once("exit", r), child.kill()));
  await sleep(500);
  rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
}
process.exitCode = failed || problems.length ? 1 : 0;
