/**
 * End to end on the real app (WebView2 + core), against the services of `docker/compose.yml`. Windows only.
 * The executable needs the debugging port, which the normal build does not open:
 *   pnpm tauri build --no-bundle --config dev/e2e.conf.json
 * Usage: node dev/e2e.mjs <path to hostdeck.exe> [filter]. The local terminals ("^local") need no service. Variables: HOSTDECK_TEST_SSH_PORT, KEEP=1 (does not close),
 * TRACE=file.json (scroll trace, for Perfetto).
 * Uses a disposable data folder; does not touch the data of the installed app.
 */
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright-core";

const exe = process.argv[2];
assert(exe, "give the path to the executable");
const SSH_PORT = Number(process.env.HOSTDECK_TEST_SSH_PORT ?? 42022);
const CDP_PORT = 9377;
const PASSWORD = "test master password";
const dir = mkdtempSync(join(tmpdir(), "hostdeck-e2e-"));
const tag = Date.now().toString(36);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const launch = async () => {
  const started = performance.now();
  const child = spawn(exe, [], {
    env: {
      ...process.env,
      HOSTDECK_DATA_DIR: join(dir, "data"),
      WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview"),
      HOSTDECK_LOG: "warn",
    },
    stdio: ["ignore", "inherit", "inherit"],
  });
  for (;;) {
    try {
      const browser = await chromium.connectOverCDP(`http://127.0.0.1:${CDP_PORT}`, { timeout: 2000 });
      const page = browser.contexts()[0]?.pages()[0];
      if (page) {
        await page.locator("input[type=password]").first().waitFor({ timeout: 15_000 });
        const ready = performance.now() - started;
        page.setDefaultTimeout(15_000);
        return { child, browser, page, ready };
      }
      await browser.close();
    } catch (e) {
      if (child.exitCode !== null) throw new Error(`the app exited with code ${child.exitCode}`, { cause: e });
      if (performance.now() - started > 40_000) throw e;
    }
    await sleep(100);
  }
};
const quit = async (app) => {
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
};

let app = await launch();
let page = app.page;
const problems = [];
const watch = (p) => {
  p.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));
  p.on("console", (m) => m.type() === "error" && problems.push(`console: ${m.text()}`));
};
watch(page);
/** Real IPC command. */
const ipc = (cmd, args = {}) => page.evaluate(([c, a]) => globalThis.__TAURI_INTERNALS__.invoke(c, a).then((ok) => ({ ok }), (error) => ({ error })), [cmd, args]).then((r) => {
  if (r.error) throw Object.assign(new Error(`${cmd}: ${JSON.stringify(r.error)}`), r.error);
  return r.ok;
});
const save = (kind, value) => ipc("entity_save", { kind, value });
const card = (name, button) => page.locator("article", { hasText: name }).first().getByRole("button", { name: button }).first().click();
const auth = (methods, extra = {}) => ({ methods, passwordSecretId: null, keySecretId: null, keyPath: null, passphraseSecretId: null, ...extra });
const host = (name, extra) => ({ id: "", name, protocol: "ssh", address: "127.0.0.1", port: SSH_PORT, groupId: null, tags: [], color: null, favorite: false, environment: "none", identityId: null, username: "deck", auth: auth([]), jumpHostIds: [], keepaliveSecs: 30, autoReconnect: true, startupCommand: null, notes: "", ...extra });
const database = (name, extra) => ({ id: "", name, driver: "postgres", hostId: null, address: "127.0.0.1", port: 45432, username: "deck", passwordSecretId: null, database: "hostdeck", filePath: null, tls: "preferred", caCertPath: null, readOnly: false, environment: "none", color: null, favorite: false, tags: [], ...extra });
const remote = (hostId, path) => ({ side: { type: "remote", hostId }, path });
const local = (path) => ({ side: { type: "local" }, path });
/** Types into the terminal. The result is checked through files on the server: drawing happens in a canvas. */
const typed = async (text) => {
  await page.locator(".xterm-helper-textarea").last().focus();
  await page.keyboard.type(text);
  await page.keyboard.press("Enter");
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
const run = (sessionId, sql, confirmations = []) =>
  page.evaluate(
    ([s, q, c]) =>
      new Promise((resolve, reject) => {
        const T = globalThis.__TAURI_INTERNALS__;
        const events = [];
        let next = 0;
        const pending = new Map();
        const id = T.transformCallback((raw) => {
          if ("end" in raw) return;
          pending.set(raw.index, raw.message);
          while (pending.has(next)) {
            const e = pending.get(next);
            pending.delete(next++);
            events.push(e);
            if (e.type === "finished") resolve(events);
          }
        });
        T.invoke("db_execute", { sessionId: s, sql: q, pageSize: 0, confirmations: c, channel: `__CHANNEL__:${id}` }).catch((e) => reject(new Error(JSON.stringify(e))));
      }),
    [sessionId, sql, confirmations],
  );
const rowsOf = (events) => events.filter((e) => e.type === "rows").flatMap((e) => e.rows);
const failure = (events) => events.find((e) => e.type === "failed")?.error;

const openShell = async (name) => {
  await page.getByRole("navigation").first().getByRole("button", { name: "Terminal" }).click();
  await page.locator("li").getByRole("button", { name: new RegExp(`^${name}`) }).first().click();
  await page.locator("[data-renderer]:visible").waitFor();
  // The shell is ready when it says where it is.
  await eventually(`${name} ready`, async () => (await page.locator("[data-test=blocks]:visible").count()) === 1);
  await sleep(2500);
};
/** Mark at the left of a command, whose title says how it ended. */
const blockOf = async (command, title) => {
  const mark = page.locator("[data-test=blocks]:visible").getByRole("button", { name: `Select ${command}`, exact: true }).last();
  await mark.waitFor();
  await eventually(`end of ${command}`, async () => title.test(await mark.getAttribute("title")));
  return mark;
};
const unlock = async () => {
  await page.locator("input[type=password]").first().fill(PASSWORD);
  await page.keyboard.press("Enter");
  await page.locator("article, [role=tab]").first().waitFor();
};
const ctx = {};
const steps = {
  async "vault: created through the UI, shows the kit"() {
    const fields = page.locator("input[type=password]");
    await fields.nth(0).fill(PASSWORD);
    await fields.nth(1).fill(PASSWORD);
    await page.keyboard.press("Enter");
    ctx.kit = (await page.locator("[data-test=kit]").innerText()).trim();
    assert(ctx.kit.length > 30);
    await page.getByRole("checkbox").first().click();
    await page.getByRole("button", { name: "Continue" }).click();
    assert.equal((await ipc("vault_status")).state, "unlocked");
  },
  async "local terminals: every shell marks its commands"() {
    const shells = (await ipc("terminal_shells")).filter((s) => ["powerShell", "bash", "wsl"].includes(s.kind));
    for (const shell of shells) {
      const posix = shell.kind !== "powerShell";
      await openShell(shell.name);
      await typed(posix ? "echo one; echo two" : "Write-Output one; Write-Output two");
      await blockOf(posix ? "echo one; echo two" : "Write-Output one; Write-Output two", /\n[\d.]+ m?s/);
      await typed(posix ? "(exit 3)" : "cmd /c exit 3");
      await blockOf(posix ? "(exit 3)" : "cmd /c exit 3", /Exit 3/);
      // Longer than a line: the text comes from the shell or from several rows.
      const long = `echo ${"abcdefghi ".repeat(30).trim()}`;
      await typed(long);
      await (await blockOf(long, /m?s$/)).click();
      await page.getByRole("toolbar", { name: "Command actions" }).getByRole("button", { name: "Filter output" }).click();
      const output = (await page.getByRole("region", { name: "Filter output" }).getByRole("listitem").allInnerTexts()).join("\n");
      assert.equal(output.replace(/\s+/g, " ").trim().split("abcdefghi").length - 1, 30, `${shell.name}: only the output`);
      await page.keyboard.press("Escape");
    }
  },
  async "local terminals: folder and branch follow the shell"() {
    const repo = join(dir, "repo é");
    mkdirSync(join(repo, "sub"), { recursive: true });
    execFileSync("git", ["init", "-q", "-b", "trunk", repo]);
    writeFileSync(join(repo, "notes.txt"), "from the terminal");
    await openShell("Windows PowerShell");
    await typed(`cd '${repo}'`);
    await page.getByRole("tab", { name: /repo é/ }).first().waitFor();
    await eventually("branch", async () => /trunk/.test(await page.getByRole("tab", { name: /repo é/ }).first().innerText()));
    ctx.repo = repo;
  },
  async "local terminals: the input editor runs several lines"() {
    await page.keyboard.press("Control+Shift+K");
    const input = page.locator("[data-test=terminal-input]:visible .cm-content");
    await input.waitFor();
    await input.click();
    await page.keyboard.type("Set-Content a.txt 'x'");
    await page.keyboard.press("Shift+Enter");
    await page.keyboard.type("Add-Content a.txt 'y'");
    await page.keyboard.press("Enter");
    await eventually("both lines ran", () => readFileSync(join(ctx.repo, "a.txt"), "utf8").replace(/\s/g, "") === "xy");
    await page.keyboard.type("Get-Content no");
    await page.keyboard.press("Tab");
    await eventually("completed", async () => /notes\.txt/.test(await input.innerText()));
    await page.keyboard.press("Enter");
    await blockOf("Get-Content notes.txt", /m?s$/);
    await page.keyboard.press("Control+Shift+K");
    await input.waitFor({ state: "detached" });
  },
  async "local terminals: come back with the app"() {
    const prefs = await ipc("preferences_get");
    await ipc("preferences_set", { value: { ...prefs, restoreSession: true } });
    await page.reload();
    if ((await ipc("vault_status")).state !== "unlocked") await unlock();
    await page.getByRole("button", { name: "Terminal", exact: true }).first().click();
    await openShell("Windows PowerShell");
    await typed(`cd '${ctx.repo}'`);
    await page.getByRole("tab", { name: /repo é/ }).first().waitFor();
    // The tabs are saved a little after they change.
    await sleep(2500);
    await quit(app);
    app = await launch();
    page = app.page;
    watch(page);
    await unlock();
    await page.getByRole("tab", { name: /repo é/ }).first().waitFor();
    await page.getByRole("tab", { name: "Deck" }).click();
  },
  async "hosts: a new record appears on the deck"() {
    const key = await ipc("secret_set", { id: null, value: readFileSync(new URL("../docker/sshd/id_test", import.meta.url), "utf8") });
    const pass = await ipc("secret_set", { id: null, value: "deck-test" });
    ctx.pass = pass;
    ctx.host = await save("host", host("srv-key", { auth: auth(["privateKey"], { keySecretId: key }), environment: "production" }));
    ctx.inner = await save("host", host("srv-inner", { address: "ssh-inner", port: 22, auth: auth(["password"], { passwordSecretId: pass }), jumpHostIds: [ctx.host.id] }));
    await page.locator("article", { hasText: "srv-inner" }).waitFor();
  },
  async "terminal: confirms the server key and runs"() {
    await card("srv-key", "Terminal");
    const dialog = page.getByRole("dialog");
    await dialog.waitFor();
    assert.match(await dialog.innerText(), /SHA256:/);
    await dialog.locator(".btn-primary").click();
    await page.locator("[data-renderer]").first().waitFor();
    await sleep(700);
    await typed(`echo "size $(stty size | cut -d' ' -f2) olé" > ~/t-${tag}.txt`);
    const text = await eventually("file written by the terminal", async () => (await ipc("file_read_text", { target: remote(ctx.host.id, `/home/deck/t-${tag}.txt`) })).content);
    assert.match(text, /^size \d{2,} olé\n$/);
    ctx.renderer = await page.locator("[data-renderer]").first().getAttribute("data-renderer");
  },
  async "terminal: 20 MB of output and still responsive"() {
    await typed(`head -c 15000000 /dev/urandom | base64; echo end > ~/f-${tag}.txt`);
    const t = Date.now();
    await eventually("end of the flood", () => ipc("file_read_text", { target: remote(ctx.host.id, `/home/deck/f-${tag}.txt`) }), 60_000);
    ctx.flood = Date.now() - t;
  },
  async "jump host: connects to the internal server"() {
    const listing = ipc("file_list", { dir: remote(ctx.inner.id, "") });
    const dialog = page.getByRole("dialog");
    await dialog.waitFor();
    await dialog.locator(".btn-primary").click();
    assert.equal((await listing).path, "/home/deck");
  },
  async "files: uploads through the queue, checks and downloads back"() {
    const source = join(dir, "upload ção.bin");
    const back = join(dir, "back.bin");
    const data = Buffer.alloc(5_000_000, "hostdeck ");
    writeFileSync(source, data);
    const path = `/home/deck/uploaded-${tag}.bin`;
    const wait = (id) =>
      page.evaluate(
        (wanted) =>
          new Promise((resolve) => {
            const T = globalThis.__TAURI_INTERNALS__;
            const cb = T.transformCallback((raw) => {
              const hit = Array.isArray(raw.message) && raw.message.find((t) => t.id === wanted && ["done", "failed", "conflict", "cancelled", "skipped"].includes(t.state));
              if (hit) resolve(hit);
            });
            void T.invoke("transfer_subscribe", { channel: `__CHANNEL__:${cb}` });
          }),
        id,
      );
    const send = async (from, to, policy = "ask") => wait((await ipc("transfer_enqueue", { requests: [{ source: from, target: to, policy }] }))[0]);
    assert.equal((await send(local(source), remote(ctx.host.id, path))).state, "done");
    assert.equal((await send(remote(ctx.host.id, path), local(back))).state, "done");
    assert(readFileSync(back).equals(data));
    assert.equal((await send(local(source), remote(ctx.host.id, path))).state, "conflict");
  },
  async "files: the pane opens and lists the server"() {
    await page.getByRole("tab", { name: /Deck/ }).or(page.getByText("Deck", { exact: true })).first().click();
    await card("srv-key", "Files");
    await page.getByText(`uploaded-${tag}.bin`).first().waitFor();
  },
  async "FTPS: checks the certificate, lists, writes and reads"() {
    const ftp = await save("host", host("site-ftps", { protocol: "ftps", port: 42121, auth: auth(["password"], { passwordSecretId: ctx.pass }) }));
    const target = remote(ftp.id, `/home/deck/ftps-${tag}.txt`);
    const listing = ipc("file_list", { dir: remote(ftp.id, "") });
    const dialog = page.getByRole("dialog");
    await dialog.getByText("X.509").waitFor();
    await dialog.locator(".btn-primary").click();
    assert.equal((await listing).path, "/home/deck");
    assert.ok((await ipc("ssh_connections")).some((c) => c.hostId === ftp.id && c.state.state === "connected"));
    await ipc("file_write_text", { target, content: "olé\n", expected: null });
    assert.equal((await ipc("file_read_text", { target })).content, "olé\n");
    await ipc("file_delete", { targets: [target] });
    await assert.rejects(ipc("forward_start", { forward: { id: "", name: "x", hostId: ftp.id, kind: "local", bindAddress: "127.0.0.1", bindPort: 0, targetAddress: "127.0.0.1", targetPort: 80, autoStart: false } }), (e) => e.code === "unsupported");
    await ipc("ssh_disconnect", { hostId: ftp.id });
    await eventually("FTP host disconnected", async () => !(await ipc("ssh_connections")).some((c) => c.hostId === ftp.id && c.state.state === "connected"));
  },
  async "files: editing detects a change on the server"() {
    const target = remote(ctx.host.id, `/home/deck/t-${tag}.txt`);
    const { version } = await ipc("file_read_text", { target });
    await ipc("file_write_text", { target, content: "new\n", expected: version });
    await assert.rejects(ipc("file_write_text", { target, content: "x", expected: version }), (e) => e.code === "remoteChanged");
  },
  async "snippet: runs on two hosts"() {
    const got = await page.evaluate(
      ([ids]) =>
        new Promise((resolve, reject) => {
          const T = globalThis.__TAURI_INTERNALS__;
          const out = [];
          const cb = T.transformCallback((raw) => "message" in raw && out.push(raw.message));
          T.invoke("snippet_run", { call: { body: "hostname; exit 3", values: {}, credentials: {} }, hostIds: ids, opId: "s1", channel: `__CHANNEL__:${cb}` }).then(() => setTimeout(() => resolve(out), 200), reject);
        }),
      [[ctx.host.id, ctx.inner.id]],
    );
    assert.equal(got.length, 2);
    assert(got.every((r) => r.exitCode === 3 && r.stdout.trim() !== ""));
  },
  async "tunnel: a local one forwards to the internal PostgreSQL"() {
    const f = await ipc("forward_start", { forward: { id: `f-${tag}`, name: "pg", hostId: ctx.host.id, kind: "local", bindAddress: "127.0.0.1", bindPort: 0, targetAddress: "postgres", targetPort: 5432, autoStart: false } });
    const db = database("x", { port: f.bindPort });
    assert.match(await ipc("db_test", { connection: db, password: "deck-test" }), /17/);
    await ipc("forward_stop", { id: f.id });
    await assert.rejects(ipc("db_test", { connection: db, password: "deck-test" }));
  },
  async "databases: through a tunnel, with exact BIGINT and NUMERIC"() {
    for (const [driver, address, port] of [["postgres", "postgres", 5432], ["mysql", "mysql", 3306]]) {
      const db = await save("dbConnection", database(`${driver}-tunnel`, { driver, address, port, hostId: ctx.host.id, passwordSecretId: ctx.pass }));
      const s = await ipc("db_open", { connectionId: db.id });
      ctx[driver] = { db, s };
      const [row] = rowsOf(await run(s, "SELECT 9223372036854775807, 12345678901234567890.123456789012345678901234567890, NULL"));
      assert.deepEqual(row, ["9223372036854775807", "12345678901234567890.123456789012345678901234567890", null]);
    }
  },
  async "databases: production inherited from the host requires confirmation"() {
    const { s } = ctx.postgres;
    const table = `e2e_${tag}`;
    await run(s, `CREATE TABLE ${table} (id bigint primary key, name text); INSERT INTO ${table} VALUES (9007199254740993, 'a'), (2, 'b')`);
    await assert.rejects(run(s, `DELETE FROM ${table}`), /confirmationRequired/);
    assert.equal(rowsOf(await run(s, `SELECT count(*) FROM ${table}`))[0][0], "2");
    const ref = { schema: "public", name: table };
    const edits = [{ type: "update", key: [{ column: "id", value: "9007199254740993" }], changes: [{ column: "name", value: "o'new" }] }];
    assert.match((await ipc("db_preview_edits", { sessionId: s, table: ref, edits })).join(), /o''new/);
    assert.equal(await ipc("db_apply_edits", { sessionId: s, table: ref, edits }), 1);
    assert.equal(rowsOf(await run(s, `SELECT name FROM ${table} WHERE id = 9007199254740993`))[0][0], "o'new");
    const [danger] = await ipc("db_inspect", { sessionId: s, sql: `DROP TABLE ${table}` });
    assert.equal(failure(await run(s, `DROP TABLE ${table}`, [danger.confirm])), undefined);
  },
  async "databases: a query through the UI fills the grid"() {
    await page.getByText("Deck", { exact: true }).first().click();
    await page.locator("aside, nav").getByText("postgres-tunnel").first().dblclick();
    await page.locator(".cm-content").first().click();
    await page.keyboard.type("SELECT g AS n FROM generate_series(1, 300) g");
    await page.keyboard.press("Escape");
    await page.keyboard.press("Control+Enter");
    await eventually("grid", async () => Number(await page.locator("[role=grid]").first().getAttribute("aria-rowcount")) >= 300);
  },
  async "databases: dump through the server"() {
    const path = join(dir, "dump.sql");
    await page.evaluate(([c, p]) => {
      const T = globalThis.__TAURI_INTERNALS__;
      return T.invoke("db_dump", { connectionId: c, path: p, opId: "d1", channel: `__CHANNEL__:${T.transformCallback(() => undefined)}` });
    }, [ctx.postgres.db.id, path]);
    assert.match(readFileSync(path, "utf8"), /PostgreSQL database dump/);
    await assert.rejects(ipc("db_restore", { connectionId: ctx.postgres.db.id, path, confirmation: "wrong", opId: "r1", channel: "__CHANNEL__:0" }), (e) => e.code === "confirmationRequired");
  },
  async "history records the queries"() {
    assert((await ipc("db_history", { connectionId: ctx.postgres.db.id, search: "generate_series", limit: 10 })).length >= 1);
  },
  async "sync: local folder, no readable names"() {
    const folder = join(dir, "sync");
    await ipc("sync_configure", { config: { type: "folder", path: folder }, migrate: false });
    await ipc("sync_now");
    assert.equal((await ipc("sync_devices")).length, 1);
    const out = execFileSync("powershell", ["-NoProfile", "-Command", `(Get-ChildItem -Recurse -File '${folder}' | Select-String -SimpleMatch 'srv-key' | Measure-Object).Count; (Get-ChildItem -Recurse -File '${folder}').Count`]).toString().trim().split(/\s+/);
    assert.equal(out[0], "0");
    assert(Number(out[1]) > 0);
  },
  async "vault: locking denies data but keeps the terminal"() {
    await ipc("vault_lock");
    await assert.rejects(ipc("entity_list", { kind: "host" }), (e) => e.code === "vaultLocked");
    await assert.rejects(ipc("secret_reveal", { id: ctx.pass }), (e) => e.code === "vaultLocked");
    await page.locator("input[type=password]").first().fill("wrong");
    await page.keyboard.press("Enter");
    await page.getByText("Wrong password").first().waitFor();
    await page.locator("input[type=password]").first().fill(PASSWORD);
    await page.keyboard.press("Enter");
    await eventually("unlock", async () => (await ipc("vault_status")).state === "unlocked");
  },
  async "secrets do not leave through entity_list"() {
    for (const kind of ["secret", "knownHost", "syncConfig"]) await assert.rejects(ipc("entity_list", { kind }), (e) => e.code === "invalidInput");
  },
  async "cleanup on the server"() {
    await ipc("file_delete", { targets: [`t-${tag}.txt`, `f-${tag}.txt`, `uploaded-${tag}.bin`].map((f) => remote(ctx.host.id, `/home/deck/${f}`)) });
  },
  async "reopen five times: data persists and the server key is remembered"() {
    const times = [];
    for (let i = 0; i < 5; i++) {
      assert(await quit(app), "the app did not exit by itself");
      app = await launch();
      page = app.page;
      watch(page);
      times.push(app.ready);
      // A key sent while the window is still appearing is lost.
      await page.waitForFunction(() => document.hasFocus());
      await page.locator("input[type=password]").first().fill(PASSWORD);
      await page.keyboard.press("Enter");
      await page.locator("article", { hasText: "srv-key" }).waitFor();
    }
    ctx.reopen = times.sort((x, y) => x - y)[2];
    assert.equal((await ipc("file_list", { dir: remote(ctx.host.id, "") })).path, "/home/deck");
  },
};

/** The app process and those of the WebView: private memory (MB) and CPU used (s). */
const usage = () => {
  const script = `$all = Get-CimInstance Win32_Process; $ids = @(${app.child.pid}); do { $n = $ids.Count; $ids = @($all | ? { $ids -contains $_.ProcessId -or $ids -contains $_.ParentProcessId } | % ProcessId) } while ($ids.Count -gt $n); $p = Get-CimInstance Win32_PerfRawData_PerfProc_Process | ? { $ids -contains $_.IDProcess }; $w = ($p | measure WorkingSetPrivate -Sum).Sum / 1MB; $c = (Get-Process -Id $ids -EA SilentlyContinue | measure CPU -Sum).Sum; "$([math]::Round($w)) $([math]::Round($c, 3)) $($ids.Count)"`;
  const [memory, cpu, count] = execFileSync("powershell", ["-NoProfile", "-Command", script]).toString().trim().replaceAll(",", ".").split(" ").map(Number);
  return { memory, cpu, count };
};
steps["measures: idle, with the deck open"] = async () => {
  await sleep(6000);
  const a = usage();
  const t = Date.now();
  await sleep(12_000);
  const b = usage();
  ctx.idle = `${b.memory} MB in ${b.count} processes, ${(((b.cpu - a.cpu) / ((Date.now() - t) / 1000)) * 100).toFixed(2)}% of one core`;
};
steps["measures: grid scrolling with 100 thousand rows"] = async () => {
  await ipc("preferences_set", { value: { ...(await ipc("preferences_get")), queryPageSize: 100_000 } });
  await sleep(500);
  await page.locator("aside, nav").getByText("postgres-tunnel").first().dblclick();
  await page.locator(".cm-content:visible").first().click();
  await page.keyboard.type("SELECT g AS id, md5(g::text) AS a, md5((g+1)::text) AS b, g * 1.37 AS v, now() AS t FROM generate_series(1, 100000) g");
  await page.keyboard.press("Escape");
  const t = Date.now();
  await page.keyboard.press("Control+Enter");
  await eventually("100 thousand rows", async () => Number(await page.locator("[role=grid]:visible").first().getAttribute("aria-rowcount")) >= 100_000, 40_000);
  const loaded = Date.now() - t;
  const scroll = () =>
    page.evaluate(async () => {
      const el = [...document.querySelectorAll("[role=grid], [role=grid] *, div")].find((e) => e.scrollHeight > 2_000_000);
      const gaps = [];
      const long = [];
      const observer = new PerformanceObserver((l) => long.push(...l.getEntries().map((e) => Math.round(e.duration))));
      observer.observe({ entryTypes: ["longtask"] });
      el.scrollTop = 0;
      let last = await new Promise(requestAnimationFrame);
      const start = last;
      while (last - start < 5000) {
        el.scrollTop += 700;
        const now = await new Promise(requestAnimationFrame);
        gaps.push(now - last);
        last = now;
      }
      observer.disconnect();
      gaps.sort((x, y) => x - y);
      return { fps: (gaps.length * 1000) / (last - start), median: gaps[gaps.length >> 1], p99: gaps[Math.floor(gaps.length * 0.99)], slow: gaps.filter((g) => g > 18).length, frames: gaps.length, long };
    });
  const text = (r) => `${r.fps.toFixed(0)} fps (median ${r.median.toFixed(1)} ms, p99 ${r.p99.toFixed(1)} ms, ${r.slow} of ${r.frames} frames above 18 ms, long tasks: ${r.long.join(", ") || "none"})`;
  const during = await scroll();
  await sleep(3000);
  const trace = process.env.TRACE ? await page.context().newCDPSession(page) : null;
  const events = [];
  if (trace) {
    trace.on("Tracing.dataCollected", (d) => events.push(...d.value));
    await trace.send("Tracing.start", { transferMode: "ReportEvents", categories: "devtools.timeline,disabled-by-default-devtools.timeline,v8,cc,gpu,viz,toplevel" });
  }
  const settled = [await scroll(), await scroll()];
  if (trace) {
    const done = new Promise((r) => trace.once("Tracing.tracingComplete", r));
    await trace.send("Tracing.end");
    await done;
    writeFileSync(process.env.TRACE, JSON.stringify(events));
  }
  ctx.grid = `loaded in ${loaded} ms; right after loading: ${text(during)}\n       later: ${settled.map(text).join("\n       later: ")}\n       with the data: ${usage().memory} MB`;
};

let failed = 0;
const first = app.ready;
const only = process.argv[3];
for (const [name, step] of Object.entries(steps)) {
  if (only && !name.startsWith("vault: created") && !new RegExp(only).test(name)) continue;
  const t = Date.now();
  try {
    await step();
    console.log(`ok     ${name} (${Date.now() - t} ms)`);
  } catch (e) {
    failed++;
    console.log(`FAILED ${name}\n       ${String(e.message).split("\n").slice(0, 6).join("\n       ")}`);
    await page.screenshot({ path: join(tmpdir(), `hostdeck-e2e-failure-${failed}.png`) }).catch(() => undefined);
  }
}
console.log(`\nstartup: ${Math.round(first)} ms (first), ${Math.round(ctx.reopen ?? 0)} ms (median of the next 5); terminal: ${ctx.renderer}; 20 MB flood: ${ctx.flood} ms`);
console.log(`idle: ${ctx.idle}\ngrid: ${ctx.grid}`);
for (const p of new Set(problems)) console.log(`page warning: ${p.slice(0, 300)}`);
if (process.env.KEEP !== "1") {
  await quit(app);
  await sleep(500);
  rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
}
console.log(failed ? `${failed} step(s) failed` : "all passed");
process.exit(failed ? 1 : 0);
