/**
 * Complete flows in the simulator, in a real browser: what unit tests do not reach (focus,
 * canvas, dragging, session cleanup). Usage: `pnpm dev:mock` and `pnpm smoke [filter]`.
 */
import assert from "node:assert/strict";
import { chromium } from "playwright-core";

const BASE = process.env.MOCK_URL ?? "http://127.0.0.1:1421/";
const browser = await chromium.launch({ channel: process.env.BROWSER ?? "chrome", headless: true, args: ["--enable-unsafe-swiftshader"] });
const args = (p, cmd) => p.evaluate((c) => globalThis.__mock.args(c), cmd);
const until = async (p, cmd, n = 1) => {
  await p.waitForFunction(([c, k]) => globalThis.__mock.args(c).length >= k, [cmd, n], { timeout: 6000 }).catch(() => assert.fail(`${cmd} was not called ${n}x`));
  return args(p, cmd);
};
const card = (p, host, name) => p.locator("article", { hasText: host }).first().getByRole("button", { name }).first().click();
const rail = (p, name) => p.getByRole("navigation").first().getByRole("button", { name }).click();
const closeTab = (p, name) => p.getByRole("button", { name: `Close ${name}` }).first().click();
const terminal = async (p, host = "web-01") => {
  await card(p, host, "Terminal");
  await p.locator("[data-renderer]").first().waitFor();
  await p.waitForTimeout(500);
};
const query = async (p, sql) => {
  await card(p, "db-primary", "Database");
  await p.locator(".cm-content").first().click();
  await type(p, sql);
};
const type = async (p, sql) => {
  await p.keyboard.press("Control+A");
  await p.keyboard.type(sql);
  await p.keyboard.press("Escape");
  await p.keyboard.press("Control+Enter");
};

const flows = {
  async "import: chooses among WinSCP sessions and DBeaver databases"(p) {
    const dialog = p.getByRole("dialog");
    const start = async (name) => {
      await p.keyboard.press("Control+K");
      await p.keyboard.type(`import from ${name}`);
      await p.keyboard.press("Enter");
      await dialog.getByRole("listitem").first().waitFor();
      if (process.env.SHOTS_DIR) await p.screenshot({ path: `${process.env.SHOTS_DIR}/import-${name}.png` });
    };
    await start("winscp");
    assert.ok(await dialog.getByRole("checkbox", { name: "cloud-backup" }).isDisabled(), "S3 cannot be chosen");
    await dialog.getByRole("checkbox", { name: "Clients / Shop / shop-internal" }).click();
    await dialog.getByRole("button", { name: "Import 2 items" }).click();
    const [host] = await until(p, "import_run");
    assert.deepEqual([host.source, host.ids], ["winscp", ["w1", "w3"]], "the one already registered starts unticked");
    await p.getByText("imported-w1").first().waitFor();
    await dialog.waitFor({ state: "detached" });
    await start("dbeaver");
    await dialog.getByRole("button", { name: "Import 2 items" }).click();
    assert.deepEqual((await until(p, "import_run", 2))[1].ids, ["d1", "d2"]);
    await p.getByText("imported-d2").first().waitFor();
  },
  async "terminal: types, acknowledges bytes and closes the session"(p) {
    await terminal(p);
    await p.keyboard.type("ls\r");
    await until(p, "terminal_ack");
    const [open] = await args(p, "terminal_open");
    assert.equal(open.source.hostId, "h-web1");
    await closeTab(p, "web-01");
    await until(p, "terminal_close");
  },
  async "terminal: the side panel records, inserts and runs commands"(p) {
    await terminal(p);
    await p.keyboard.type("ls\r");
    await until(p, "terminal_history_add");
    assert.equal((await args(p, "terminal_history_add"))[0].command, "ls");
    await p.keyboard.press("Control+Shift+Y");
    await p.getByRole("button", { name: "Run ls", exact: true }).click();
    await until(p, "terminal_history_add", 2);
    await p.getByRole("tab", { name: "Themes" }).click();
    await p.getByRole("radio", { name: "Nord" }).click();
    await until(p, "preferences_set");
  },
  async "databases: a group and a database inside it"(p) {
    const dialog = p.getByRole("dialog");
    await p.locator("aside").getByText("Databases", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: "New group" }).click();
    await dialog.locator("input").first().fill("Reports");
    await dialog.getByRole("button", { name: "Save" }).click();
    await until(p, "entity_save");
    assert.equal((await args(p, "entity_save"))[0].value.scope, "database");
    await p.locator("aside").getByText("Reports", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: "New database in this group" }).click();
    await dialog.waitFor();
  },
  async "terminal: pasting several lines asks for confirmation"(p) {
    await terminal(p);
    await p.evaluate(() => {
      const data = new DataTransfer();
      data.setData("text/plain", "echo a\necho b\n");
      document.querySelector(".xterm-helper-textarea").dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
    });
    const before = (await args(p, "terminal_write")).length;
    await p.getByRole("dialog").getByRole("button", { name: "Paste" }).click();
    const writes = await until(p, "terminal_write", before + 1);
    assert.match(writes.map((w) => w.data).join(""), /echo a[\r\n]+echo b/);
  },
  async "terminal: WebGL releases the hidden tab's context and recovers it"(p) {
    await terminal(p);
    const kind = () => p.locator("[data-renderer]").first().getAttribute("data-renderer");
    assert.equal(await kind(), "webgl");
    await rail(p, "Deck");
    await p.waitForTimeout(300);
    assert.equal(await kind(), "dom");
    await p.getByRole("tab", { name: /web-01/ }).click();
    await p.waitForTimeout(400);
    assert.equal(await kind(), "webgl");
    // Context loss (driver restarted): the terminal carries on, with the ordinary renderer.
    await p.evaluate(() => {
      for (const c of document.querySelectorAll("[data-renderer] canvas")) c.getContext("webgl2")?.getExtension("WEBGL_lose_context")?.loseContext();
    });
    await p.waitForFunction(() => document.querySelector("[data-renderer]").dataset.renderer === "dom", null, { timeout: 8000 });
    await p.keyboard.type("ls\r");
    await p.waitForFunction(() => document.querySelector(".xterm-rows")?.textContent.includes("bootstrap"));
  },
  async "terminal: splitting does not restart the existing session"(p) {
    await terminal(p);
    await p.keyboard.press("Control+Shift+D");
    await until(p, "terminal_open", 2);
    await p.waitForTimeout(400);
    assert.equal((await args(p, "terminal_close")).length, 0);
    assert.equal(await p.locator("[data-renderer]").count(), 2);
  },
  async "database: edit a cell, review the SQL and apply"(p) {
    await query(p, "SELECT * FROM public.orders;");
    const grid = p.locator("canvas").first();
    await grid.waitFor();
    await p.waitForTimeout(400);
    const box = await grid.boundingBox();
    await p.mouse.dblclick(box.x + 390, box.y + 40);
    await p.keyboard.press("Control+A");
    await p.keyboard.type("refunded");
    await p.keyboard.press("Enter");
    await p.locator("[data-test=review]").click();
    const sql = await p.locator("[data-test=edit-sql]").textContent();
    assert.match(sql, /UPDATE "public"\."orders" SET "status" = 'refunded' WHERE "id" = '9007199254700409930'/);
    assert.equal((await args(p, "db_apply_edits")).length, 0, "nothing may be written before the confirmation");
    await p.getByRole("button", { name: /^Apply/ }).click();
    const [applied] = await until(p, "db_apply_edits");
    assert.equal(applied.edits[0].key[0].value, "9007199254700409930");
  },
  async "database: format the SQL"(p) {
    await query(p, "select id,total from orders where total>10 order by id");
    await p.getByRole("button", { name: /format/i }).click();
    await p.waitForFunction(() => document.querySelectorAll(".cm-line").length > 5);
  },
  async "database: DROP in production requires typing the name"(p) {
    await query(p, "DROP TABLE orders;");
    const dialog = p.getByRole("dialog");
    const run = dialog.locator("button[type=submit]");
    assert.equal(await run.isDisabled(), true);
    await dialog.locator("input").fill("orders");
    await run.click();
    const [executed] = await until(p, "db_execute");
    assert.deepEqual(executed.confirmations, ["orders"]);
  },
  async "database: cancelling the confirmation does not run it"(p) {
    await query(p, "DELETE FROM customers");
    await p.getByRole("dialog").getByRole("button", { name: "Cancel" }).click();
    await p.waitForTimeout(300);
    assert.equal((await args(p, "db_execute")).length, 0);
  },
  async "database: next page on scroll and session closed with the tab"(p) {
    await query(p, "SELECT * FROM events");
    await p.locator("canvas").first().waitFor();
    await p.waitForTimeout(300);
    const box = await p.locator("canvas").first().boundingBox();
    await p.mouse.move(box.x + 200, box.y + 200);
    await p.mouse.wheel(0, 60_000);
    await until(p, "db_fetch_more");
    const opened = (await args(p, "db_open")).length;
    await closeTab(p, "shop (primary)");
    await until(p, "db_close", opened);
  },
  async "database: clicking the header sorts BIGINT exactly"(p) {
    await query(p, "SELECT * FROM public.orders;");
    await p.locator("canvas").first().waitFor();
    await p.waitForTimeout(400);
    const box = await p.locator("canvas").first().boundingBox();
    const first = () => p.getByRole("gridcell").first().textContent();
    assert.equal(await first(), "9007199254700409930");
    await p.mouse.click(box.x + 90, box.y + 12);
    await p.waitForTimeout(150);
    await p.mouse.click(box.x + 90, box.y + 12);
    await p.waitForTimeout(150);
    assert.equal(await p.locator("[aria-sort=descending]").count(), 1);
    assert.equal(await first(), "9007199254700410429");
  },
  async "database: the accessible mirror follows the selection"(p) {
    await query(p, "SELECT * FROM public.orders;");
    await p.locator("canvas").first().waitFor();
    await p.waitForTimeout(300);
    const grid = p.getByRole("grid");
    await grid.focus();
    await p.keyboard.press("ArrowDown");
    await p.keyboard.press("ArrowRight");
    const active = await grid.getAttribute("aria-activedescendant");
    assert.ok(active);
    assert.equal(await p.locator(`[id="${active}"]`).textContent(), "Rafael Teixeira");
    await p.keyboard.press("Control+C");
    const [copied] = await until(p, "plugin:clipboard-manager|write_text");
    assert.equal(copied.text, "Rafael Teixeira");
  },
  async "files: dragging between panes enqueues the upload"(p) {
    await card(p, "web-01", "Files");
    await p.getByText("artisan").first().waitFor();
    const from = await p.getByText("october-report.pdf").first().boundingBox();
    const to = await p.getByText("robots.txt").first().boundingBox();
    await p.mouse.move(from.x + 10, from.y + 5);
    await p.mouse.down();
    await p.mouse.move(from.x + 40, from.y + 20, { steps: 4 });
    await p.mouse.move(to.x + 40, to.y + 80, { steps: 8 });
    await p.mouse.up();
    const [{ requests }] = await until(p, "transfer_enqueue");
    assert.equal(requests[0].target.path, "/var/www/shop/october-report.pdf");
    assert.equal(requests[0].target.side.hostId, "h-web1");
    await p.getByText("october-report.pdf").nth(1).waitFor();
  },
  async "files: dropping from the system uses the pane under the cursor"(p) {
    await card(p, "web-01", "Files");
    const row = await p.getByText("artisan").first().boundingBox();
    await p.evaluate(([x, y]) => {
      const position = { x: x * devicePixelRatio, y: y * devicePixelRatio };
      globalThis.__mock.emit("tauri://drag-enter", { paths: ["C:\\tmp\\note.txt"], position });
      globalThis.__mock.emit("tauri://drag-over", { position });
      globalThis.__mock.emit("tauri://drag-drop", { paths: ["C:\\tmp\\note.txt"], position });
    }, [row.x, row.y]);
    const [{ requests }] = await until(p, "transfer_enqueue");
    assert.deepEqual([requests[0].source.path, requests[0].target.path], ["C:\\tmp\\note.txt", "/var/www/shop/note.txt"]);
  },
  async "files: the editor saves with the version it read"(p) {
    await card(p, "web-01", "Files");
    await p.getByText("nginx.conf").first().dblclick();
    await p.locator(".cm-content").first().click();
    await p.keyboard.type("# test ");
    await p.keyboard.press("Control+S");
    const [saved] = await until(p, "file_write_text");
    assert.ok(saved.expected?.sha256);
  },
  async "window: shows itself and does not close with an unsaved file"(p) {
    await until(p, "plugin:window|show");
    await card(p, "web-01", "Files");
    await p.getByText("nginx.conf").first().dblclick();
    await p.locator(".cm-content").first().click();
    await p.keyboard.type("x");
    const close = () => p.evaluate(() => globalThis.__mock.emit("tauri://close-requested", null));
    await close();
    await p.getByRole("dialog").getByRole("button", { name: "Cancel" }).click();
    await p.waitForTimeout(200);
    assert.equal((await args(p, "plugin:window|destroy")).length, 0);
    await close();
    await p.getByRole("dialog").locator(".btn-danger").click();
    await until(p, "plugin:window|destroy");
  },
  async "snippet: only runs after the host list is confirmed"(p) {
    await rail(p, "Snippets");
    await p.getByRole("button", { name: "Run" }).first().click();
    const dialog = p.getByRole("dialog");
    await dialog.getByText("web-01", { exact: true }).click();
    await dialog.getByText("web-02", { exact: true }).click();
    assert.equal((await args(p, "snippet_run")).length, 0);
    await dialog.locator("footer .btn-primary").click();
    // There are production hosts in the list: the acceptance still has to be ticked.
    const go = dialog.locator("footer .btn-primary");
    assert.equal(await go.isDisabled(), true);
    await dialog.getByRole("checkbox").click();
    await go.click();
    const [run] = await until(p, "snippet_run");
    assert.deepEqual([run.command, run.hostIds.toSorted()], ["df -h /", ["h-web1", "h-web2"]]);
  },
  async "2FA: answers the server's request"(p) {
    await p.evaluate(() => globalThis.__mock.emit("ssh:auth-prompt", { requestId: "r9", prompt: { hostLabel: "bastion", name: "", instructions: "", prompts: [{ label: "Code:", echo: true }] } }));
    await p.getByRole("dialog").locator("input").fill("123456");
    await p.keyboard.press("Enter");
    const [answer] = await until(p, "ssh_answer_prompt");
    assert.deepEqual([answer.requestId, answer.answers], ["r9", ["123456"]]);
  },
  async "new key: Esc refuses"(p) {
    await p.evaluate(() => globalThis.__mock.emit("ssh:host-key", { requestId: "k1", info: { address: "a", port: 22, algorithm: "ssh-ed25519", fingerprint: "SHA256:x", publicKey: "" } }));
    await p.getByRole("dialog").waitFor();
    assert.equal(await p.evaluate(() => document.activeElement.textContent), "Don't connect");
    await p.keyboard.press("Escape");
    const [answer] = await until(p, "ssh_answer_host_key");
    assert.equal(answer.accept, false);
  },
  async "FTP: files only, and the form shows only what applies"(p) {
    const dialog = p.getByRole("dialog");
    const card = p.getByRole("article", { name: "hosted-site" });
    await card.getByText("ftps://site@ftp.hosting.example.com").waitFor();
    assert.equal(await card.getByRole("button", { name: "Open terminal on hosted-site" }).count(), 0);
    await card.getByRole("button", { name: "Open files on hosted-site" }).click();
    const listed = await until(p, "file_list", 2);
    assert.ok(listed.some((a) => a.dir.side.hostId === "h-ftp"));
    // Only the local side offers a terminal.
    assert.equal(await p.getByRole("button", { name: "Open terminal in this folder" }).count(), 1);
    await closeTab(p, "hosted-site");

    await p.getByRole("button", { name: "New host" }).first().click();
    await dialog.getByLabel("Address").fill("ftp://ana@ftp.example.com");
    await dialog.getByLabel("Address").press("Tab");
    assert.equal(await dialog.getByLabel("Port").inputValue(), "21");
    await dialog.getByText("cross the network in readable form").waitFor();
    if (process.env.SHOTS_DIR) await p.screenshot({ path: `${process.env.SHOTS_DIR}/ftp-host.png` });
    assert.equal(await dialog.getByText("Jump hosts").count(), 0);
    assert.equal(await dialog.getByText("Private key").count(), 0);
    await dialog.getByRole("button", { name: "Save" }).click();
    const saved = (await until(p, "entity_save")).at(-1).value;
    assert.deepEqual([saved.protocol, saved.port, saved.username, saved.auth.methods], ["ftp", 21, "ana", ["password"]]);

    await p.evaluate(() => globalThis.__mock.emit("ssh:host-key", { requestId: "k2", info: { address: "ftp", port: 21, algorithm: "X.509", fingerprint: "AA:BB", publicKey: "" } }));
    await dialog.getByText("isn't from a recognized authority").waitFor();
    if (process.env.SHOTS_DIR) await p.screenshot({ path: `${process.env.SHOTS_DIR}/ftp-certificate.png` });
    await dialog.getByRole("button", { name: "Trust and connect" }).click();
    assert.equal((await until(p, "ssh_answer_host_key"))[0].accept, true);
  },
  async "palette: opens the terminal from the keyboard"(p) {
    await p.keyboard.press("Control+K");
    await p.keyboard.type("bastion");
    await p.keyboard.press("Enter");
    const [open] = await until(p, "terminal_open");
    assert.equal(open.source.hostId, "h-bastion");
  },
  async "host: a full address fills the form and the password goes to the vault"(p) {
    await p.getByRole("button", { name: "New host" }).first().click();
    const dialog = p.getByRole("dialog");
    await dialog.getByLabel("Address").fill("root@10.9.8.7:2200");
    await p.keyboard.press("Tab");
    await dialog.getByLabel("Password", { exact: false }).first().fill("s3nha");
    await dialog.getByRole("button", { name: "Save" }).click();
    const [saved] = await until(p, "entity_save");
    assert.deepEqual([saved.value.address, saved.value.port, saved.value.username], ["10.9.8.7", 2200, "root"]);
    assert.ok(saved.value.auth.passwordSecretId);
    assert.ok(!JSON.stringify(saved.value).includes("s3nha"));
  },
  async "locking hides everything, blocks shortcuts and preserves the session"(p) {
    await terminal(p);
    await p.evaluate(() => globalThis.__mock.emit("vault:changed", { state: "locked", keychainAvailable: true, keychainEnabled: false }));
    await p.locator("input[type=password]").waitFor();
    assert.equal(await p.locator("[data-renderer]").first().isVisible(), false);
    await p.keyboard.press("Control+K");
    await p.keyboard.press("Control+Shift+T");
    await p.waitForTimeout(300);
    assert.equal(await p.getByRole("dialog").count(), 0);
    assert.equal((await args(p, "terminal_open")).length, 1);
    await p.locator("input[type=password]").fill("wrong");
    await p.keyboard.press("Enter");
    await p.getByRole("alert").first().waitFor();
    await p.locator("input[type=password]").fill("right");
    await p.keyboard.press("Enter");
    await p.locator("[data-renderer]").first().waitFor();
    assert.equal((await args(p, "terminal_close")).length, 0);
  },
  async "workspace: save and restore the tabs"(p) {
    await terminal(p);
    await p.keyboard.press("Control+Shift+D");
    await until(p, "terminal_open", 2);
    const dialog = p.getByRole("dialog");
    await p.getByRole("button", { name: "Workspaces" }).click();
    await dialog.locator("input").fill("On call");
    await dialog.getByRole("button", { name: "Save current tabs" }).click();
    await until(p, "entity_save");
    await p.keyboard.press("Escape");
    await closeTab(p, "web-01");
    await until(p, "terminal_close", 2);
    await p.getByRole("button", { name: "Workspaces" }).click();
    await dialog.getByRole("button", { name: "Open" }).click();
    await until(p, "terminal_open", 4);
  },
};

const only = process.argv[2];
const queue = Object.entries(flows).filter(([name]) => !only || new RegExp(only, "i").test(name));
let failed = 0;
await Promise.all(
  Array.from({ length: 4 }, async () => {
    for (let f = queue.shift(); f; f = queue.shift()) {
      const context = await browser.newContext({ viewport: { width: 1360, height: 860 }, locale: "en-US" });
      // The same effect as Tauri's `freezePrototype`.
      await context.addInitScript(() => Object.freeze(Object.prototype));
      const page = await context.newPage();
      page.setDefaultTimeout(8000);
      const errors = [];
      page.on("pageerror", (e) => errors.push(e.message));
      page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
      try {
        await page.goto(BASE, { timeout: 60_000 });
        await page.locator("article").first().waitFor({ timeout: 40_000 });
        await f[1](page);
        assert.deepEqual(errors, []);
        console.log(`ok ${f[0]}`);
      } catch (e) {
        failed++;
        console.log(`FAILED ${f[0]}\n   ${e.message.split("\n").slice(0, 7).join("\n   ")}${errors.length ? `\n   console: ${errors.join(" | ")}` : ""}`);
        if (process.env.SHOTS_DIR) await page.screenshot({ path: `${process.env.SHOTS_DIR}/failure-${failed}.png` });
      }
      await context.close();
    }
  }),
);
await browser.close();
process.exitCode = failed ? 1 : 0;
