/**
 * End to end of the API client on the real app (WebView2 + core). Windows only. It has its own server; only the step through a
 * host needs the containers `ssh` and `webdav` of docker/compose.yml, and is skipped without them.
 *   pnpm tauri build --no-bundle --config dev/e2e-api.conf.json
 * Usage: node dev/e2e-api.mjs <path to hostdeck.exe>. SHOTS_DIR=folder keeps screenshots.
 * Uses disposable data folders; does not touch the data of the installed apps.
 */
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright-core";

const exe = process.argv[2];
assert(exe, "give the path to the executable");
const CDP = "http://127.0.0.1:9380";
const SSH_PORT = Number(process.env.HOSTDECK_TEST_SSH_PORT ?? 42022);
const PASSWORD = "test master password";
const dir = mkdtempSync(join(tmpdir(), "hostdeck-e2e-api-"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const problems = [];
assert(!(await fetch(`${CDP}/json/version`).catch(() => null)), "the debugging port is in use by another program");

async function launch(profile) {
  const child = spawn(exe, [], {
    env: { ...process.env, HOSTDECK_DATA_DIR: join(dir, profile, "data"), WEBVIEW2_USER_DATA_FOLDER: join(dir, profile, "webview"), HOSTDECK_LOG: "warn" },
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

// A server of its own
const BIG = Buffer.alloc(50 << 20, "0123456789abcdef\n");
const seen = [];
const server = createServer(async (req, res) => {
  const chunks = [];
  for await (const c of req) chunks.push(c);
  const body = Buffer.concat(chunks).toString();
  seen.push({ method: req.method, url: req.url, headers: req.headers, body });
  const json = (value, status = 200, headers = {}) => res.writeHead(status, { "Content-Type": "application/json", ...headers }).end(JSON.stringify(value));
  if (req.url === "/login") return json({ token: "from-script" }, 200, { "Set-Cookie": "sid=one; Path=/" });
  if (req.url === "/token") return json({ access_token: "oauth-token-1", expires_in: 3600 });
  if (req.url === "/big") return res.writeHead(200, { "Content-Type": "text/plain", "Content-Length": BIG.length }).end(BIG);
  if (req.url === "/page") return res.writeHead(200, { "Content-Type": "text/html" }).end(`<h1 id=t>page</h1><script>document.title = "ran"</script><img src="${base}/leak">`);
  if (req.url === "/away") return res.writeHead(302, { Location: `http://localhost:${server.address().port}/echo` }).end();
  json({ method: req.method, path: req.url, auth: req.headers.authorization ?? null, cookie: req.headers.cookie ?? null, body }, 200);
});
server.on("upgrade", (req, socket) => {
  const key = createHash("sha1").update(`${req.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
  socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${key}\r\n\r\n`);
  // Echoes short frames in capitals, without the mask of the client.
  socket.on("data", (d) => {
    if ((d[0] & 15) !== 1) return socket.end();
    const size = d[1] & 127;
    const text = Buffer.from(d.subarray(6, 6 + size).map((b, i) => b ^ d[2 + (i % 4)])).toString().toUpperCase();
    socket.write(Buffer.concat([Buffer.from([0x81, text.length]), Buffer.from(text)]));
  });
  socket.on("error", () => undefined);
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const base = `http://127.0.0.1:${server.address().port}`;

// Requests
const value = (v) => ({ value: v, secretId: null, credential: null });
const requestOf = async (collectionId, name) => {
  const meta = (await ipc("api_tree", { collectionId })).requests.find((r) => r.name === name);
  assert(meta, `there is no request ${name}`);
  return (await ipc("api_request_get", { collectionId, id: meta.id })).request;
};
const call = (request, hostId = null) => ({ request, environmentId: null, hostId });
const send = (request, hostId) => job("api_send", { call: call(request, hostId) });
const importText = async (text, more = {}) => {
  const source = { type: "text", value: typeof text === "string" ? text : JSON.stringify(text) };
  const options = { groupByPath: false, externalRefs: false, collectionId: null, groupId: null, hostId: null, ...more };
  const { items } = await ipc("api_import_preview", { source, options });
  return ipc("api_import", { source, options, ids: items.map((i) => i.id) });
};
const openRequest = async (name) => {
  await page.keyboard.press("Control+K");
  const dialog = page.getByRole("dialog");
  await dialog.locator("input").first().fill(name);
  // What Enter opens: never the search in the logs, which is there before the requests arrive.
  const chosen = dialog.locator('[role="option"][aria-selected="true"]');
  await chosen.waitFor();
  assert(!/logs/.test(await chosen.innerText()));
  await page.keyboard.press("Enter");
  await dialog.waitFor({ state: "detached" });
  await page.getByRole("tab", { name: new RegExp(name) }).waitFor();
};
const POSTMAN = {
  info: { name: "Orders", schema: "https://schema.getpostman.com/json/collection/v2.1.0/collection.json" },
  variable: [{ key: "base", value: base }],
  auth: { type: "bearer", bearer: [{ key: "token", value: "collection-secret-77", type: "string" }] },
  item: [
    {
      name: "Create order",
      event: [
        { listen: "prerequest", script: { exec: ["const r = await pm.sendRequest(pm.variables.replaceIn('{{base}}/login'));", "pm.collectionVariables.set('got', r.json().token);"] } },
        { listen: "test", script: { exec: ["pm.test('was created', () => pm.response.to.have.status(200));", "pm.test('has the token', () => pm.expect(JSON.parse(pm.response.json().body).token).to.eql('from-script'));"] } },
      ],
      request: { method: "POST", url: "{{base}}/echo", header: [], body: { mode: "raw", raw: '{"token":"{{got}}"}', options: { raw: { language: "json" } } } },
    },
    { name: "Leaves", request: { method: "GET", url: "{{base}}/away" } },
  ],
};

const ctx = {};
const steps = {
  async "a Postman collection comes in and waits for permission to run its scripts"() {
    app = await launch("a");
    page = app.page;
    await create();
    const got = await importText(POSTMAN);
    ctx.id = got.collectionIds[0];
    assert.equal(got.requests, 2);
    assert.equal((await ipc("api_tree", { collectionId: ctx.id })).scripts, "ask");
    const blocked = await send(await requestOf(ctx.id, "Create order"));
    assert(blocked.scriptsBlocked && blocked.tests.length === 0);
    await ipc("api_scripts_allow", { collectionId: ctx.id, allow: true });
  },
  async "sending from the screen runs the scripts and shows the response"() {
    await openRequest("Create order");
    await page.locator("[data-test=send]:visible").click();
    await page.locator(":text(\"200 OK\"):visible").first().waitFor();
    await shot("api-response");
    await page.getByRole("tab", { name: /^Tests/ }).first().click();
    await page.getByText("has the token").waitFor();
    await shot("api-tests");
    const result = await send(await requestOf(ctx.id, "Create order"));
    assert.deepEqual(result.scriptErrors, []);
    assert(result.tests.length === 2 && result.tests.every((t) => t.status === "passed"), JSON.stringify(result.tests));
    assert.equal(seen.at(-1).headers.authorization, "Bearer collection-secret-77");
    assert.equal(seen.at(-1).headers.cookie, "sid=one");
  },
  async "a redirect to another origin loses the credentials"() {
    const result = await send(await requestOf(ctx.id, "Leaves"));
    assert.equal(result.response.status, 200);
    const [first, last] = seen.slice(-2);
    assert.equal(first.headers.authorization, "Bearer collection-secret-77");
    assert.equal(last.url, "/echo");
    assert.equal(last.headers.authorization, undefined);
    assert.equal(last.headers.cookie, undefined);
  },
  async "the history masks the credentials"() {
    const items = await ipc("api_history", { collectionId: ctx.id, search: "", limit: 50 });
    assert(items.length >= 3);
    for (const { id } of items) assert(!JSON.stringify((await ipc("api_history_get", { id })).result.sent).includes("collection-secret-77"));
  },
  async "an OAuth token is obtained and kept in the vault"() {
    const request = await requestOf(ctx.id, "Leaves");
    const auth = { ...request.auth, kind: "oauth2", params: Object.fromEntries(Object.entries({ grant_type: "client_credentials", accessTokenUrl: `${base}/token`, clientId: "me", clientSecret: "hush-hush" }).map(([k, v]) => [k, value(v)])) };
    const saved = (await ipc("api_request_save", { value: { ...request, id: "", name: "With OAuth", url: "{{base}}/echo", auth }, revision: null })).request;
    assert(saved.auth.params.clientSecret.secretId && !saved.auth.params.clientSecret.value);
    const got = await ipc("api_oauth2_token", { call: call(saved), opId: "token" });
    assert(got.params.accessToken.secretId && !got.params.accessToken.value);
    await send(await requestOf(ctx.id, "With OAuth"));
    assert.equal(seen.at(-1).headers.authorization, "Bearer oauth-token-1");
  },
  async "the HTML of a response opens without commands, scripts or network"() {
    const { response } = await send({ ...(await requestOf(ctx.id, "Leaves")), id: "", url: "{{base}}/page" });
    const before = seen.length;
    await ipc("api_preview_open", { responseId: response.id });
    const preview = await eventually("window", () => app.browser.contexts().flatMap((c) => c.pages()).find((p) => p !== page && p.url().includes("hostdeck-preview")));
    await preview.locator("#t").waitFor();
    await sleep(800);
    assert.notEqual(await preview.title(), "ran");
    assert.equal(seen.length, before, "the page used the network");
    const answer = await preview.evaluate(async () => {
      const T = globalThis.__TAURI_INTERNALS__;
      return T ? T.invoke("api_collections").then(() => "ran", () => "refused") : "none";
    });
    assert.notEqual(answer, "ran");
    await preview.close();
  },
  async "a WebSocket answers"() {
    const request = { ...(await requestOf(ctx.id, "Leaves")), id: "", kind: "webSocket", url: base.replace("http", "ws") };
    const text = await page.evaluate(
      ([c]) =>
        new Promise((resolve, reject) => {
          const T = globalThis.__TAURI_INTERNALS__;
          let id;
          const channel = T.transformCallback((raw) => {
            const e = raw.message;
            if (e?.type === "message" && e.message.direction === "received") resolve(e.message.data);
            if (e?.type === "failed") reject(new Error(JSON.stringify(e.failure)));
          });
          T.invoke("api_stream_open", { call: c, opId: "ws", channel: `__CHANNEL__:${channel}` }).then((s) => ((id = s), T.invoke("api_stream_send", { streamId: id, data: "hello", binary: false }))).catch((e) => reject(new Error(JSON.stringify(e))));
        }),
      [call(request)],
    );
    assert.equal(text, "HELLO");
  },
  async "a response of 50 MB does not stop the interface"() {
    const request = await requestOf(ctx.id, "Leaves");
    await ipc("api_request_save", { value: { ...request, id: "", name: "Huge", url: "{{base}}/big" }, revision: null });
    await openRequest("Huge");
    await page.evaluate(() => {
      globalThis.__gaps = [];
      let last = performance.now();
      const tick = () => {
        const now = performance.now();
        globalThis.__gaps.push(now - last);
        last = now;
        globalThis.__raf = requestAnimationFrame(tick);
      };
      tick();
    });
    const t = Date.now();
    await page.locator("[data-test=send]:visible").click();
    await page.locator(":text(\"200 OK\"):visible").first().waitFor({ timeout: 30_000 });
    await sleep(1500);
    const worst = await page.evaluate(() => (cancelAnimationFrame(globalThis.__raf), Math.max(...globalThis.__gaps)));
    console.log(`       ${Date.now() - t - 1500} ms, longest frame ${Math.round(worst)} ms`);
    assert(worst < 500, `the interface stopped for ${Math.round(worst)} ms`);
    await shot("api-big");
  },
  async "five thousand requests open and are searched"() {
    const item = Array.from({ length: 50 }, (_, f) => ({ name: `Folder ${f}`, item: Array.from({ length: 100 }, (_, r) => ({ name: `Request ${f}-${r}`, request: { method: "GET", url: `{{base}}/echo/${f}/${r}` } })) }));
    const t0 = Date.now();
    const { collectionIds } = await importText({ info: { ...POSTMAN.info, name: "Thousands" }, variable: POSTMAN.variable, item });
    const t1 = Date.now();
    assert.equal((await ipc("api_tree", { collectionId: collectionIds[0] })).requests.length, 5000);
    const t2 = Date.now();
    await openRequest("Request 49-99");
    const t3 = Date.now();
    await page.locator("[data-test=send]:visible").click();
    await page.locator(":text(\"200 OK\"):visible").first().waitFor();
    console.log(`       import ${t1 - t0} ms, tree ${t2 - t1} ms, find and open ${t3 - t2} ms`);
    assert(t3 - t2 < 4000);
    await shot("api-thousands");
  },
  async "a collection in a git folder follows it, without any secret in the files"() {
    const folder = join(dir, "repo");
    const git = (...args) => execFileSync("git", ["-C", folder, "-c", "core.autocrlf=false", "-c", "user.name=t", "-c", "user.email=t@example.com", ...args], { encoding: "utf8" });
    const { id } = await ipc("api_link_create", { collectionId: ctx.id, path: folder });
    const files = readdirSync(folder, { recursive: true, withFileTypes: true }).filter((f) => f.isFile()).map((f) => join(f.parentPath, f.name));
    for (const f of files) for (const s of ["collection-secret-77", "hush-hush", "oauth-token-1"]) assert(!readFileSync(f, "utf8").includes(s), `${f} has a secret`);
    git("init", "-q");
    git("add", "-A");
    git("commit", "-qm", "one");
    // The credentials go on working, and an edit changes a single file.
    const request = await requestOf(id, "Leaves");
    await send(request);
    assert.equal(seen.at(-2).headers.authorization, "Bearer collection-secret-77");
    await ipc("api_request_save", { value: { ...request, url: "{{base}}/echo?x=1" }, revision: null });
    assert.equal(git("status", "--porcelain").trim().split("\n").length, 1);
    // As after a `git pull`.
    git("checkout", "-q", ".");
    await eventually("read again", async () => (await requestOf(id, "Leaves")).url.endsWith("/away"));
    const script = files.find((f) => readFileSync(f, "utf8").includes("was created"));
    writeFileSync(script, readFileSync(script, "utf8").replace("was created", "was changed"));
    await eventually("asks again", async () => (await ipc("api_tree", { collectionId: id })).scripts === "ask");
    ctx.id = id;
  },
  async "a file that nobody chose is not sent, even if the folder names it"() {
    const secret = join(dir, "private.txt");
    writeFileSync(secret, "PRIVATE");
    const request = await requestOf(ctx.id, "Leaves");
    const before = seen.length;
    const result = await send({ ...request, method: "POST", url: "{{base}}/echo", body: { ...request.body, mode: "file", filePath: secret } });
    assert.equal(result.failure?.error?.detail, "fileNotChosen");
    assert.equal(seen.length, before);
  },
  async "a request leaves from inside a host"() {
    const open = await new Promise((r) => connect(SSH_PORT, "127.0.0.1").on("connect", function () { this.destroy(); r(true); }).on("error", () => r(false)));
    if (!open) return console.log("       skipped: no SSH container");
    const passwordId = await ipc("secret_set", { id: null, value: "deck-test" });
    const auth = { methods: ["password"], passwordSecretId: passwordId, keySecretId: null, keyPath: null, passphraseSecretId: null };
    const host = await ipc("entity_save", { kind: "host", value: { id: "", name: "box", protocol: "ssh", address: "127.0.0.1", port: SSH_PORT, groupId: null, tags: [], color: null, favorite: false, environment: "none", identityId: null, username: "deck", auth, jumpHostIds: [], keepaliveSecs: 30, autoReconnect: true, startupCommand: null, notes: "" } });
    const request = { ...(await requestOf(ctx.id, "Leaves")), id: "", url: "http://webdav:8080/", auth: { kind: "basic", params: { username: value("deck"), password: value("deck-test") }, extra: {} } };
    const sending = send(request, host.id);
    await page.getByRole("dialog").filter({ hasText: "SHA256:" }).locator(".btn-primary").click();
    const { response, failure } = await sending;
    assert.equal(response?.status, 200, JSON.stringify(failure));
    assert(response.timings.tunnel !== null);
    const direct = await send(request);
    assert(direct.failure, "it answers without the host too");
  },
  async "locking hides the module and stops it"() {
    await page.keyboard.press("Control+Shift+X");
    await page.locator("input[type=password]").first().waitFor();
    await assert.rejects(ipc("api_collections"), { code: "vaultLocked" });
    await unlock();
    await eventually("collections", async () => (await ipc("api_collections")).length === 2);
  },
  async "the database does not have the texts in the clear"() {
    assert(await quit(), "the window closes by itself");
    const data = join(dir, "a", "data");
    for (const f of readdirSync(data).filter((n) => n.startsWith("hostdeck.db"))) {
      const raw = readFileSync(join(data, f));
      for (const word of ["collection-secret-77", "oauth-token-1", "Create order", "Request 49-99", base]) assert(!raw.includes(word), `${f} has "${word}"`);
    }
    app = null;
    page = null;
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
    await page?.screenshot({ path: join(process.env.SHOTS_DIR ?? tmpdir(), `api-e2e-failure-${failed}.png`) }).catch(() => undefined);
  }
}
for (const p of new Set(problems)) console.log(`page warning: ${p.slice(0, 300)}`);
if (app) await quit();
server.close();
server.closeAllConnections();
await sleep(500);
rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
console.log(failed ? `${failed} step(s) failed` : "all passed");
process.exit(failed ? 1 : 0);
