/**
 * Ponta a ponta no app real (WebView2 + núcleo), contra os serviços de `docker/compose.yml`. Só Windows.
 * O executável precisa da porta de depuração, que o build normal não abre:
 *   pnpm tauri build --no-bundle --config dev/e2e.conf.json
 * Uso: node dev/e2e.mjs <caminho do hostdeck.exe>. Variáveis: HOSTDECK_TEST_SSH_PORT, KEEP=1 (não fecha),
 * TRACE=arquivo.json (trace da rolagem, para o Perfetto).
 * Usa uma pasta de dados descartável; não toca nos dados do app instalado.
 */
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright-core";

const exe = process.argv[2];
assert(exe, "informe o caminho do executável");
const SSH_PORT = Number(process.env.HOSTDECK_TEST_SSH_PORT ?? 42022);
const CDP_PORT = 9377;
const PASSWORD = "senha mestra de teste";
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
      if (child.exitCode !== null) throw new Error(`o app saiu com código ${child.exitCode}`, { cause: e });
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
    /* já saiu */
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
/** Comando IPC real. */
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
/** Digita no terminal. O resultado é conferido por arquivos no servidor: o desenho é em canvas. */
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
  throw new Error(`não aconteceu: ${what}${last ? ` (${last.message})` : ""}`);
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

const ctx = {};
const steps = {
  async "cofre: cria pela interface e mostra o kit"() {
    const fields = page.locator("input[type=password]");
    await fields.nth(0).fill(PASSWORD);
    await fields.nth(1).fill(PASSWORD);
    await page.keyboard.press("Enter");
    ctx.kit = (await page.locator("[data-test=kit]").innerText()).trim();
    assert(ctx.kit.length > 30);
    await page.getByRole("checkbox").first().click();
    await page.getByRole("button", { name: "Continuar" }).click();
    assert.equal((await ipc("vault_status")).state, "unlocked");
  },
  async "hosts: cadastro aparece no deck"() {
    const key = await ipc("secret_set", { id: null, value: readFileSync(new URL("../docker/sshd/id_test", import.meta.url), "utf8") });
    const pass = await ipc("secret_set", { id: null, value: "deck-test" });
    ctx.pass = pass;
    ctx.host = await save("host", host("srv-chave", { auth: auth(["privateKey"], { keySecretId: key }), environment: "production" }));
    ctx.inner = await save("host", host("srv-interno", { address: "ssh-inner", port: 22, auth: auth(["password"], { passwordSecretId: pass }), jumpHostIds: [ctx.host.id] }));
    await page.locator("article", { hasText: "srv-interno" }).waitFor();
  },
  async "terminal: confirma a chave do servidor e executa"() {
    await card("srv-chave", "Terminal");
    const dialog = page.getByRole("dialog");
    await dialog.waitFor();
    assert.match(await dialog.innerText(), /SHA256:/);
    await dialog.locator(".btn-primary").click();
    await page.locator("[data-renderer]").first().waitFor();
    await sleep(700);
    await typed(`echo "tamanho $(stty size | cut -d' ' -f2) olá" > ~/t-${tag}.txt`);
    const text = await eventually("arquivo escrito pelo terminal", async () => (await ipc("file_read_text", { target: remote(ctx.host.id, `/home/deck/t-${tag}.txt`) })).content);
    assert.match(text, /^tamanho \d{2,} olá\n$/);
    ctx.renderer = await page.locator("[data-renderer]").first().getAttribute("data-renderer");
  },
  async "terminal: 20 MB de saída e ainda responde"() {
    await typed(`head -c 15000000 /dev/urandom | base64; echo fim > ~/f-${tag}.txt`);
    const t = Date.now();
    await eventually("fim da enxurrada", () => ipc("file_read_text", { target: remote(ctx.host.id, `/home/deck/f-${tag}.txt`) }), 60_000);
    ctx.flood = Date.now() - t;
  },
  async "jump host: conecta ao servidor interno"() {
    const listing = ipc("file_list", { dir: remote(ctx.inner.id, "") });
    const dialog = page.getByRole("dialog");
    await dialog.waitFor();
    await dialog.locator(".btn-primary").click();
    assert.equal((await listing).path, "/home/deck");
  },
  async "arquivos: envia pela fila, confere e baixa de volta"() {
    const source = join(dir, "enviar ção.bin");
    const back = join(dir, "voltou.bin");
    const data = Buffer.alloc(5_000_000, "hostdeck ");
    writeFileSync(source, data);
    const path = `/home/deck/enviado-${tag}.bin`;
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
  async "arquivos: painel abre e lista o servidor"() {
    await page.getByRole("tab", { name: /Deck/ }).or(page.getByText("Deck", { exact: true })).first().click();
    await card("srv-chave", "Arquivos");
    await page.getByText(`enviado-${tag}.bin`).first().waitFor();
  },
  async "FTPS: confere o certificado, lista, grava e lê"() {
    const ftp = await save("host", host("site-ftps", { protocol: "ftps", port: 42121, auth: auth(["password"], { passwordSecretId: ctx.pass }) }));
    const target = remote(ftp.id, `/home/deck/ftps-${tag}.txt`);
    const listing = ipc("file_list", { dir: remote(ftp.id, "") });
    const dialog = page.getByRole("dialog");
    await dialog.getByText("X.509").waitFor();
    await dialog.locator(".btn-primary").click();
    assert.equal((await listing).path, "/home/deck");
    assert.ok((await ipc("ssh_connections")).some((c) => c.hostId === ftp.id && c.state.state === "connected"));
    await ipc("file_write_text", { target, content: "olá\n", expected: null });
    assert.equal((await ipc("file_read_text", { target })).content, "olá\n");
    await ipc("file_delete", { targets: [target] });
    await assert.rejects(ipc("forward_start", { forward: { id: "", name: "x", hostId: ftp.id, kind: "local", bindAddress: "127.0.0.1", bindPort: 0, targetAddress: "127.0.0.1", targetPort: 80, autoStart: false } }), (e) => e.code === "unsupported");
    await ipc("ssh_disconnect", { hostId: ftp.id });
    await eventually("host FTP desconectado", async () => !(await ipc("ssh_connections")).some((c) => c.hostId === ftp.id && c.state.state === "connected"));
  },
  async "arquivos: edição detecta mudança no servidor"() {
    const target = remote(ctx.host.id, `/home/deck/t-${tag}.txt`);
    const { version } = await ipc("file_read_text", { target });
    await ipc("file_write_text", { target, content: "novo\n", expected: version });
    await assert.rejects(ipc("file_write_text", { target, content: "x", expected: version }), (e) => e.code === "remoteChanged");
  },
  async "snippet: roda em dois hosts"() {
    const got = await page.evaluate(
      ([ids]) =>
        new Promise((resolve, reject) => {
          const T = globalThis.__TAURI_INTERNALS__;
          const out = [];
          const cb = T.transformCallback((raw) => "message" in raw && out.push(raw.message));
          T.invoke("snippet_run", { command: "hostname; exit 3", hostIds: ids, opId: "s1", channel: `__CHANNEL__:${cb}` }).then(() => setTimeout(() => resolve(out), 200), reject);
        }),
      [[ctx.host.id, ctx.inner.id]],
    );
    assert.equal(got.length, 2);
    assert(got.every((r) => r.exitCode === 3 && r.stdout.trim() !== ""));
  },
  async "túnel: local encaminha até o PostgreSQL interno"() {
    const f = await ipc("forward_start", { forward: { id: `f-${tag}`, name: "pg", hostId: ctx.host.id, kind: "local", bindAddress: "127.0.0.1", bindPort: 0, targetAddress: "postgres", targetPort: 5432, autoStart: false } });
    const db = database("x", { port: f.bindPort });
    assert.match(await ipc("db_test", { connection: db, password: "deck-test" }), /17/);
    await ipc("forward_stop", { id: f.id });
    await assert.rejects(ipc("db_test", { connection: db, password: "deck-test" }));
  },
  async "bancos: por túnel, com BIGINT e NUMERIC exatos"() {
    for (const [driver, address, port] of [["postgres", "postgres", 5432], ["mysql", "mysql", 3306]]) {
      const db = await save("dbConnection", database(`${driver}-tunel`, { driver, address, port, hostId: ctx.host.id, passwordSecretId: ctx.pass }));
      const s = await ipc("db_open", { connectionId: db.id });
      ctx[driver] = { db, s };
      const [row] = rowsOf(await run(s, "SELECT 9223372036854775807, 12345678901234567890.123456789012345678901234567890, NULL"));
      assert.deepEqual(row, ["9223372036854775807", "12345678901234567890.123456789012345678901234567890", null]);
    }
  },
  async "bancos: produção herdada do host exige confirmação"() {
    const { s } = ctx.postgres;
    const table = `e2e_${tag}`;
    await run(s, `CREATE TABLE ${table} (id bigint primary key, nome text); INSERT INTO ${table} VALUES (9007199254740993, 'a'), (2, 'b')`);
    await assert.rejects(run(s, `DELETE FROM ${table}`), /confirmationRequired/);
    assert.equal(rowsOf(await run(s, `SELECT count(*) FROM ${table}`))[0][0], "2");
    const ref = { schema: "public", name: table };
    const edits = [{ type: "update", key: [{ column: "id", value: "9007199254740993" }], changes: [{ column: "nome", value: "o'novo" }] }];
    assert.match((await ipc("db_preview_edits", { sessionId: s, table: ref, edits })).join(), /o''novo/);
    assert.equal(await ipc("db_apply_edits", { sessionId: s, table: ref, edits }), 1);
    assert.equal(rowsOf(await run(s, `SELECT nome FROM ${table} WHERE id = 9007199254740993`))[0][0], "o'novo");
    const [danger] = await ipc("db_inspect", { sessionId: s, sql: `DROP TABLE ${table}` });
    assert.equal(failure(await run(s, `DROP TABLE ${table}`, [danger.confirm])), undefined);
  },
  async "bancos: consulta pela interface preenche a grade"() {
    await page.getByText("Deck", { exact: true }).first().click();
    await page.locator("aside, nav").getByText("postgres-tunel").first().dblclick();
    await page.locator(".cm-content").first().click();
    await page.keyboard.type("SELECT g AS n FROM generate_series(1, 300) g");
    await page.keyboard.press("Escape");
    await page.keyboard.press("Control+Enter");
    await eventually("grade", async () => Number(await page.locator("[role=grid]").first().getAttribute("aria-rowcount")) >= 300);
  },
  async "bancos: dump pelo servidor"() {
    const path = join(dir, "dump.sql");
    await page.evaluate(([c, p]) => {
      const T = globalThis.__TAURI_INTERNALS__;
      return T.invoke("db_dump", { connectionId: c, path: p, opId: "d1", channel: `__CHANNEL__:${T.transformCallback(() => undefined)}` });
    }, [ctx.postgres.db.id, path]);
    assert.match(readFileSync(path, "utf8"), /PostgreSQL database dump/);
    await assert.rejects(ipc("db_restore", { connectionId: ctx.postgres.db.id, path, confirmation: "errado", opId: "r1", channel: "__CHANNEL__:0" }), (e) => e.code === "confirmationRequired");
  },
  async "histórico registra as consultas"() {
    assert((await ipc("db_history", { connectionId: ctx.postgres.db.id, search: "generate_series", limit: 10 })).length >= 1);
  },
  async "sync: pasta local, sem nomes legíveis"() {
    const folder = join(dir, "sync");
    await ipc("sync_configure", { config: { type: "folder", path: folder }, migrate: false });
    await ipc("sync_now");
    assert.equal((await ipc("sync_devices")).length, 1);
    const out = execFileSync("powershell", ["-NoProfile", "-Command", `(Get-ChildItem -Recurse -File '${folder}' | Select-String -SimpleMatch 'srv-chave' | Measure-Object).Count; (Get-ChildItem -Recurse -File '${folder}').Count`]).toString().trim().split(/\s+/);
    assert.equal(out[0], "0");
    assert(Number(out[1]) > 0);
  },
  async "cofre: bloquear nega dados, mas mantém o terminal"() {
    await ipc("vault_lock");
    await assert.rejects(ipc("entity_list", { kind: "host" }), (e) => e.code === "vaultLocked");
    await assert.rejects(ipc("secret_reveal", { id: ctx.pass }), (e) => e.code === "vaultLocked");
    await page.locator("input[type=password]").first().fill("errada");
    await page.keyboard.press("Enter");
    await page.getByText("Senha incorreta").first().waitFor();
    await page.locator("input[type=password]").first().fill(PASSWORD);
    await page.keyboard.press("Enter");
    await eventually("desbloqueio", async () => (await ipc("vault_status")).state === "unlocked");
  },
  async "segredos não saem por entity_list"() {
    for (const kind of ["secret", "knownHost", "syncConfig"]) await assert.rejects(ipc("entity_list", { kind }), (e) => e.code === "invalidInput");
  },
  async "limpeza no servidor"() {
    await ipc("file_delete", { targets: [`t-${tag}.txt`, `f-${tag}.txt`, `enviado-${tag}.bin`].map((f) => remote(ctx.host.id, `/home/deck/${f}`)) });
  },
  async "reabrir cinco vezes: dados persistem e a chave do servidor é lembrada"() {
    const times = [];
    for (let i = 0; i < 5; i++) {
      assert(await quit(app), "o app não encerrou sozinho");
      app = await launch();
      page = app.page;
      watch(page);
      times.push(app.ready);
      // Uma tecla enviada enquanto a janela ainda está aparecendo se perde.
      await page.waitForFunction(() => document.hasFocus());
      await page.locator("input[type=password]").first().fill(PASSWORD);
      await page.keyboard.press("Enter");
      await page.locator("article", { hasText: "srv-chave" }).waitFor();
    }
    ctx.reopen = times.sort((x, y) => x - y)[2];
    assert.equal((await ipc("file_list", { dir: remote(ctx.host.id, "") })).path, "/home/deck");
  },
};

/** Processo do app e os da WebView: memória privada (MB) e CPU consumida (s). */
const usage = () => {
  const script = `$all = Get-CimInstance Win32_Process; $ids = @(${app.child.pid}); do { $n = $ids.Count; $ids = @($all | ? { $ids -contains $_.ProcessId -or $ids -contains $_.ParentProcessId } | % ProcessId) } while ($ids.Count -gt $n); $p = Get-CimInstance Win32_PerfRawData_PerfProc_Process | ? { $ids -contains $_.IDProcess }; $w = ($p | measure WorkingSetPrivate -Sum).Sum / 1MB; $c = (Get-Process -Id $ids -EA SilentlyContinue | measure CPU -Sum).Sum; "$([math]::Round($w)) $([math]::Round($c, 3)) $($ids.Count)"`;
  const [memory, cpu, count] = execFileSync("powershell", ["-NoProfile", "-Command", script]).toString().trim().replaceAll(",", ".").split(" ").map(Number);
  return { memory, cpu, count };
};
steps["medidas: ocioso, com o deck aberto"] = async () => {
  await sleep(6000);
  const a = usage();
  const t = Date.now();
  await sleep(12_000);
  const b = usage();
  ctx.idle = `${b.memory} MB em ${b.count} processos, ${(((b.cpu - a.cpu) / ((Date.now() - t) / 1000)) * 100).toFixed(2)}% de um núcleo`;
};
steps["medidas: rolagem da grade com 100 mil linhas"] = async () => {
  await ipc("preferences_set", { value: { ...(await ipc("preferences_get")), queryPageSize: 100_000 } });
  await sleep(500);
  await page.locator("aside, nav").getByText("postgres-tunel").first().dblclick();
  await page.locator(".cm-content").first().click();
  await page.keyboard.type("SELECT g AS id, md5(g::text) AS a, md5((g+1)::text) AS b, g * 1.37 AS v, now() AS t FROM generate_series(1, 100000) g");
  await page.keyboard.press("Escape");
  const t = Date.now();
  await page.keyboard.press("Control+Enter");
  await eventually("100 mil linhas", async () => Number(await page.locator("[role=grid]").first().getAttribute("aria-rowcount")) >= 100_000, 40_000);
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
  const text = (r) => `${r.fps.toFixed(0)} fps (mediana ${r.median.toFixed(1)} ms, p99 ${r.p99.toFixed(1)} ms, ${r.slow} de ${r.frames} quadros acima de 18 ms, tarefas longas: ${r.long.join(", ") || "nenhuma"})`;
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
  ctx.grid = `carga em ${loaded} ms; logo após a carga: ${text(during)}\n       depois: ${settled.map(text).join("\n       depois: ")}\n       com os dados: ${usage().memory} MB`;
};

let failed = 0;
const first = app.ready;
for (const [name, step] of Object.entries(steps)) {
  const t = Date.now();
  try {
    await step();
    console.log(`ok     ${name} (${Date.now() - t} ms)`);
  } catch (e) {
    failed++;
    console.log(`FALHOU ${name}\n       ${String(e.message).split("\n").slice(0, 6).join("\n       ")}`);
    await page.screenshot({ path: join(tmpdir(), `hostdeck-e2e-falha-${failed}.png`) }).catch(() => undefined);
  }
}
console.log(`\nabertura: ${Math.round(first)} ms (primeira), ${Math.round(ctx.reopen ?? 0)} ms (mediana de 5 seguintes); terminal: ${ctx.renderer}; enxurrada de 20 MB: ${ctx.flood} ms`);
console.log(`ocioso: ${ctx.idle}\ngrade: ${ctx.grid}`);
for (const p of new Set(problems)) console.log(`aviso da página: ${p.slice(0, 300)}`);
if (process.env.KEEP !== "1") {
  await quit(app);
  await sleep(500);
  rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
}
console.log(failed ? `${failed} passo(s) falharam` : "tudo passou");
process.exit(failed ? 1 : 0);
