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
const local = async (p) => {
  await p.keyboard.press("Control+Shift+T");
  await until(p, "terminal_open");
  await p.waitForTimeout(500);
};
const desktop = async (p, name, phase = "open") => {
  await p.keyboard.press("Control+K");
  await p.keyboard.type(name);
  await p.getByRole("option", { name: new RegExp(name) }).first().click();
  await p.locator(`[data-desktop=${phase}]`).waitFor();
};
const shot = async (p, name) => process.env.SHOTS_DIR && p.screenshot({ path: `${process.env.SHOTS_DIR}/${name}.png` });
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

// Notes
const inspector = async (p, tab) => {
  const details = p.getByRole("complementary", { name: "Note details" });
  if (!(await details.count())) await p.getByRole("button", { name: "Note details" }).click();
  await details.getByRole("tab", { name: tab }).click();
  return details;
};
const editor = (p) => p.locator(".cm-content:visible").first();
const treeItem = (p, name) => p.getByRole("treeitem", { name, exact: true });
const notebook = async (p) => {
  await rail(p, "Notes");
  await treeItem(p, "Welcome").waitFor();
};
/** Opens by name with the palette and waits for the text. */
const openNote = async (p, name) => {
  await p.keyboard.press("Control+Shift+O");
  const dialog = p.getByRole("dialog");
  await dialog.locator("input").first().fill(name);
  await dialog.getByRole("option", { name }).first().waitFor();
  await p.keyboard.press("Enter");
  await dialog.waitFor({ state: "detached" });
};
const openText = async (p, name) => {
  await openNote(p, name);
  await editor(p).waitFor();
};
const noteBody = (p, ref) => p.evaluate((r) => globalThis.__mock.notes.get(r).body, ref);
const noteHas = (p, ref, text) =>
  p.waitForFunction(([r, t]) => globalThis.__mock.notes.list().some((n) => (n.id === r || n.name === r) && globalThis.__mock.notes.get(n.id).body.includes(t)), [ref, text], { timeout: 8000 })
    .catch(async () => assert.fail(`${ref} has no "${text}": ${JSON.stringify((await noteBody(p, ref).catch(() => "no such note")).slice(0, 300))}`));
const newNote = async (p) => {
  const before = (await args(p, "note_create")).length;
  await p.getByRole("button", { name: "New note", exact: true }).first().click();
  await until(p, "note_create", before + 1);
  // The name comes first: Enter accepts it and goes to the text.
  await p.waitForTimeout(300);
  if (await p.evaluate(() => document.activeElement?.tagName === "INPUT")) await p.keyboard.press("Enter");
  await editor(p).waitFor();
  await editor(p).click();
};

// APIs
const apiRequest = async (p, name) => {
  await p.locator("aside").first().getByText("Shop API", { exact: true }).waitFor();
  await p.keyboard.press("Control+K");
  const dialog = p.getByRole("dialog");
  await dialog.locator("input").first().fill(name);
  // The search in the logs, which is there from the start, is never what Enter would open.
  const chosen = dialog.locator('[role="option"][aria-selected="true"]');
  await chosen.waitFor();
  assert.match(await chosen.innerText(), new RegExp(name));
  assert.doesNotMatch(await chosen.innerText(), /logs/);
  await chosen.click();
  await dialog.waitFor({ state: "detached" });
  await p.getByRole("tab", { name: new RegExp(name) }).waitFor();
};
const sendButton = (p) => p.locator("[data-test=send]");
const address = (p) => p.getByRole("combobox", { name: "Address" }).or(p.getByRole("textbox", { name: "Address" })).first();
const apis = async (p, tab) => {
  await rail(p, "APIs");
  if (tab) await p.getByRole("tab", { name: tab, exact: true }).click();
};
const mockApi = (p, fn, ...a) => p.evaluate(([f, x]) => globalThis.__mock.api[f](...x), [fn, a]);

// Containers
const row = (p, name) => p.locator("[data-container]").filter({ has: p.getByRole("button", { name: `Show ${name}`, exact: true }) });
const containers = async (p) => {
  await rail(p, "Containers");
  await p.locator("[data-container]").first().waitFor();
};
const engine = async (p, name) => {
  await p.getByRole("combobox", { name: "Engine" }).click();
  await p.getByRole("option", { name }).click();
};

const flows = {
  async "api: send, edit and save a request"(p) {
    await apiRequest(p, "List orders");
    await sendButton(p).click();
    await until(p, "api_send");
    await p.getByText("200 OK").first().waitFor();
    await p.getByText("9007199254700409930").first().waitFor();
    await address(p).click();
    await p.keyboard.press("End");
    await p.keyboard.type("&page=2");
    await p.keyboard.press("Control+S");
    await until(p, "api_request_save");
    const saved = await mockApi(p, "request", "ar-orders");
    assert.ok(saved.query.some((q) => q.key === "page" && q.value === "2"), JSON.stringify(saved.query));
  },
  async "api: the device login shows the code to type"(p) {
    await apiRequest(p, "Health");
    await p.getByRole("tab", { name: "Auth", exact: false }).first().click();
    for (const [field, value] of [["Authentication", "OAuth 2.0"], ["Grant type", "Device code"]]) {
      await p.getByRole("combobox", { name: field, exact: true }).click();
      await p.getByRole("option", { name: value, exact: true }).click();
    }
    const code = p.locator("[data-test=device-code]");
    await p.getByRole("button", { name: "Get token" }).click();
    await code.getByText("WDJB-MJHT").waitFor();
    await p.getByRole("button", { name: "Cancel", exact: true }).click();
    await code.waitFor({ state: "detached" });
    await p.getByRole("button", { name: "Get token" }).click();
    await code.waitFor();
    await p.getByText("Token received and stored in the vault").waitFor();
    await code.waitFor({ state: "detached" });
  },
  async "api: a draft survives closing the collection"(p) {
    await apiRequest(p, "Health");
    await address(p).click();
    await p.keyboard.press("End");
    await p.keyboard.type("/deep");
    await p.waitForFunction(() => globalThis.__mock.api.draft("ar-health")?.url.endsWith("/deep"));
    await closeTab(p, "Shop API");
    await sendButton(p).waitFor({ state: "detached" });
    await apiRequest(p, "Health");
    await p.waitForTimeout(400);
    assert.match(await address(p).evaluate((el) => el.value ?? el.textContent), /health\/deep$/);
    assert.ok(!(await mockApi(p, "request", "ar-health")).url.endsWith("/deep"), "it was saved without asking");
  },
  async "api: import a file and open the collection"(p) {
    await apis(p);
    await p.getByRole("button", { name: "Import", exact: true }).click();
    const dialog = p.getByRole("dialog");
    await dialog.getByRole("button", { name: "Choose files" }).click();
    await dialog.getByText("Billing API").first().waitFor();
    assert.equal((await args(p, "api_import")).length, 0);
    await dialog.getByRole("button", { name: "Import", exact: true }).click();
    const [call] = await until(p, "api_import");
    assert.equal(call.ids.length, 1);
    await dialog.getByRole("button", { name: "Open", exact: true }).click();
    await dialog.waitFor({ state: "detached" });
    await p.getByRole("button", { name: "Close Billing API" }).first().waitFor();
  },
  async "api: import what was dropped or pasted"(p) {
    await apis(p);
    await p.getByRole("button", { name: "Import", exact: true }).click();
    const dialog = p.getByRole("dialog");
    await dialog.getByRole("tab", { name: "Text or address" }).click();
    await dialog.locator("textarea").fill("curl https://api.example.com/v1/users");
    await dialog.getByRole("button", { name: "Read", exact: true }).click();
    await dialog.getByRole("checkbox").first().waitFor();
    // Unchecking everything leaves nothing to import.
    await dialog.getByRole("checkbox").first().click();
    assert.ok(await dialog.getByRole("button", { name: "Import", exact: true }).isDisabled());
    await dialog.locator("textarea").fill("https://api.example.com/openapi.json");
    await dialog.getByRole("button", { name: "Download" }).click();
    assert.equal((await until(p, "api_import_preview", 2))[1].source.type, "url");
  },
  async "api: switch the environment"(p) {
    await apis(p);
    await p.getByRole("button", { name: "Environment of Shop API" }).click();
    await p.getByRole("menuitemcheckbox", { name: "Local" }).or(p.getByRole("menuitem", { name: "Local" })).first().click();
    assert.deepEqual((await until(p, "api_environment_select"))[0], { collectionId: "a-shop", environmentId: "e-local" });
    await apiRequest(p, "Health");
    await sendButton(p).click();
    assert.equal((await until(p, "api_send"))[0].call.environmentId, "e-local");
  },
  async "api: edit an environment, with a value only of this computer"(p) {
    await apis(p, "Environments");
    await p.getByRole("button", { name: /^Production/ }).click();
    await p.getByRole("button", { name: /^Staging/ }).click();
    await p.getByLabel("Value of customerId", { exact: true }).fill("77");
    await p.getByLabel("Value of customerId on this computer").fill("88");
    await p.getByRole("button", { name: "Save", exact: true }).click();
    await until(p, "api_environment_save");
    const [own] = await until(p, "api_local_value_set");
    assert.deepEqual([own.scope, own.key, own.value.value], ["e-staging", "customerId", "88"]);
    const saved = (await mockApi(p, "environments")).find((e) => e.id === "e-staging");
    assert.equal(saved.variables.find((v) => v.key === "customerId").value.value, "77");
    assert.ok(saved.variables.find((v) => v.key === "token").value.secretId, "the secret was lost");
    // Leaving with something not saved asks first.
    await p.getByLabel("Value of customerId", { exact: true }).fill("99");
    await p.getByRole("tab", { name: "Collections" }).click();
    await p.getByRole("alertdialog").or(p.getByRole("dialog")).getByRole("button", { name: "Discard", exact: true }).click();
    await p.getByRole("button", { name: "Run Shop API" }).waitFor();
  },
  async "api: production shows the stripe"(p) {
    await apiRequest(p, "List orders");
    const stripe = p.locator(".prod-strip:visible[role=note]");
    assert.equal(await stripe.count(), 0);
    await apiRequest(p, "List charges");
    await stripe.first().waitFor();
  },
  async "api: the scripts from outside wait for permission"(p) {
    await apiRequest(p, "List charges");
    await sendButton(p).click();
    const dialog = p.getByRole("dialog");
    await dialog.locator("pre").first().waitFor();
    assert.equal((await args(p, "api_send")).length, 0);
    await dialog.getByRole("button", { name: "Allow scripts" }).click();
    assert.deepEqual((await until(p, "api_scripts_allow"))[0], { collectionId: "a-pay", allow: true });
    await until(p, "api_send");
    // The answer holds for the next ones.
    await p.getByText("200 OK").first().waitFor();
    await sendButton(p).click();
    await until(p, "api_send", 2);
    assert.equal(await dialog.count(), 0);
  },
  async "api: run a collection, filter the failures and export the report"(p) {
    await apis(p);
    await p.getByRole("button", { name: "Run Shop API" }).click();
    await p.getByRole("checkbox", { name: "Run Import customers" }).click();
    await p.getByLabel("Iterations").fill("2");
    await p.getByRole("button", { name: "Run 9 requests" }).click();
    await p.getByRole("button", { name: "Export report" }).waitFor({ timeout: 20_000 });
    await p.getByText("18 of 18").waitFor();
    const [{ options }] = await args(p, "api_run");
    assert.equal(options.iterations, 2);
    assert.equal(options.items.length, 9);
    assert.ok(!options.items.some((i) => i.id === "ar-import"));
    const list = p.getByRole("listbox", { name: "Results" });
    assert.equal(await list.getByRole("option").count(), 18);
    await p.getByRole("tab", { name: "Failures (2)" }).click();
    assert.equal(await list.getByRole("option").count(), 2);
    await p.getByText("expected response to have status code 200 but got 409").waitFor();
    await p.getByRole("button", { name: "Export report" }).click();
    await p.getByRole("menuitem", { name: "JUnit XML" }).click();
    assert.equal((await until(p, "api_run_report"))[0].format, "junit");
  },
  async "api: running in production has marks and no question"(p) {
    await apis(p);
    await p.getByRole("button", { name: "Run Payments" }).click();
    await p.getByRole("button", { name: /^Run \d+ requests$/ }).click();
    const ask = p.getByRole("alertdialog").or(p.getByRole("dialog"));
    await ask.getByRole("button", { name: "Send without scripts" }).click();
    await until(p, "api_run");
    assert.equal(await ask.count(), 0);
    await p.locator("footer").getByText("Production", { exact: true }).waitFor();
  },
  async "api: create, edit and delete a collection"(p) {
    await apis(p);
    await p.getByRole("button", { name: "New collection" }).last().click();
    const dialog = p.getByRole("dialog");
    await dialog.getByLabel("Name").first().fill("Fresh API");
    await dialog.getByRole("tab", { name: /^Connection/ }).click();
    await dialog.getByLabel(/^Proxy/).fill("nonsense");
    assert.ok(await dialog.getByRole("button", { name: "Save" }).isDisabled());
    await dialog.getByLabel(/^Proxy/).fill("http://proxy.example.com:3128");
    await dialog.getByRole("button", { name: "Save" }).click();
    await dialog.waitFor({ state: "detached" });
    await p.getByRole("button", { name: "Close Fresh API" }).first().waitFor();
    assert.equal((await mockApi(p, "collections")).find((c) => c.name === "Fresh API").proxy, "http://proxy.example.com:3128");
    await p.locator("aside").first().getByText("Fresh API", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: "Delete" }).click();
    await p.getByRole("alertdialog").or(p.getByRole("dialog")).getByRole("button", { name: "Delete" }).click();
    await until(p, "api_collection_delete");
    await p.getByRole("button", { name: "Close Fresh API" }).first().waitFor({ state: "detached" });
  },
  async "api: export with the secrets only when asked"(p) {
    await p.locator("aside").first().getByText("Shop API", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: "Export" }).click();
    const dialog = p.getByRole("dialog");
    await dialog.getByRole("button", { name: "Choose the file" }).click();
    assert.equal((await until(p, "api_export"))[0].options.secrets, false);
    await dialog.getByRole("button", { name: "Close" }).last().click();
    await dialog.waitFor({ state: "detached" });
  },
  async "api: update from the specification"(p) {
    await p.locator("aside").first().getByText("Shop API", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: "Update from specification" }).click();
    const dialog = p.getByRole("dialog");
    await dialog.getByRole("checkbox").first().waitFor();
    await dialog.getByRole("button", { name: /^Update \d+ request/ }).click();
    const [call] = await until(p, "api_spec_apply");
    assert.ok(call.choices.length > 0 && call.choices.every((c) => c.force === false));
  },
  async "api: keep a collection in a folder and bring it back"(p) {
    const menu = async (name) => {
      await p.locator("aside").first().getByText("Shop API", { exact: true }).click({ button: "right" });
      await p.getByRole("menuitem", { name }).click();
    };
    await menu("Keep in a folder");
    const dialog = p.getByRole("dialog");
    await dialog.getByRole("button", { name: "Browse" }).click();
    await dialog.getByRole("button", { name: "Move to the folder" }).click();
    await until(p, "api_link_create");
    await dialog.waitFor({ state: "detached" });
    await menu("Bring back to the vault");
    await p.getByRole("alertdialog").or(p.getByRole("dialog")).getByRole("button", { name: "Bring back to the vault" }).click();
    await until(p, "api_link_detach");
  },
  async "api: request through a host"(p) {
    await p.locator("aside").first().getByText("monitoring", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: "New API request through this host" }).click();
    const dialog = p.getByRole("dialog");
    await dialog.getByRole("option", { name: "Shop API" }).click();
    await sendButton(p).waitFor();
    await sendButton(p).click();
    assert.equal((await until(p, "api_send"))[0].call.hostId, "h-mon");
  },
  async "api: drag a collection to another group"(p) {
    const side = p.locator("aside").first();
    const from = side.getByText("Shop API", { exact: true });
    await from.scrollIntoViewIfNeeded();
    const to = side.locator("[data-key='g:g-a-int']");
    const [a, b] = [await from.boundingBox(), await to.boundingBox()];
    await p.mouse.move(a.x + 10, a.y + 8);
    await p.mouse.down();
    await p.mouse.move(b.x + 40, b.y + 8, { steps: 6 });
    await p.mouse.up();
    assert.equal((await until(p, "api_collection_save"))[0].value.groupId, "g-a-int");
    // Escape gives up.
    await p.mouse.move(b.x + 40, b.y + 8 + 26 * 2);
    await p.mouse.down();
    await p.mouse.move(b.x + 40, b.y - 60, { steps: 6 });
    await p.keyboard.press("Escape");
    await p.mouse.up();
    await p.waitForTimeout(200);
    assert.equal((await args(p, "api_collection_save")).length, 1);
  },
  async "api: files dropped on the page go to the import"(p) {
    await apis(p);
    const box = await p.locator("[data-drop-panel]").first().boundingBox();
    await p.evaluate(({ x, y }) => {
      const position = { x: x * devicePixelRatio, y: y * devicePixelRatio };
      globalThis.__mock.emit("tauri://drag-drop", { paths: ["C:\\tmp\\broken.json"], position });
    }, { x: box.x + box.width / 2, y: box.y + box.height / 2 });
    const dialog = p.getByRole("dialog");
    await dialog.getByRole("alert").first().waitFor();
    assert.deepEqual((await until(p, "api_import_preview"))[0].source, { type: "paths", value: ["C:\\tmp\\broken.json"] });
    assert.ok(await dialog.getByRole("button", { name: "Import", exact: true }).isDisabled());
  },
  async "api: a folder in use says why it was refused"(p) {
    await p.locator("aside").first().getByText("Shop API", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: "Keep in a folder" }).click();
    const dialog = p.getByRole("dialog");
    await dialog.getByLabel("Folder", { exact: true }).fill("C:\\full");
    await dialog.getByRole("button", { name: "Move to the folder" }).click();
    await dialog.getByText("The folder is not empty").waitFor();
  },
  async "api: a block of a note opens as a request"(p) {
    await notebook(p);
    await newNote(p);
    await p.keyboard.insertText("```http\nPOST https://api.example.com/orders\nX-Id: 7\n\n{\"a\": 1}\n```\n\nafter");
    await p.getByRole("button", { name: "Open as a request" }).first().click({ force: true });
    await p.getByRole("dialog").getByRole("option", { name: "Shop API" }).click();
    await sendButton(p).click();
    const [{ call }] = await until(p, "api_send");
    assert.deepEqual([call.request.method, call.request.url, call.request.body.raw], ["POST", "https://api.example.com/orders", '{"a": 1}']);
  },
  async "api: locking clears what is on the screen"(p) {
    await apiRequest(p, "List orders");
    await p.getByRole("button", { name: /lock/i }).last().click();
    await p.locator("input[type=password]").waitFor();
    assert.equal(await sendButton(p).count(), 0);
    assert.equal(await p.getByText("{{base}}").count(), 0);
  },
  async "notes: create, type and save by itself"(p) {
    await notebook(p);
    await newNote(p);
    await p.keyboard.type("Fresh text of the smoke test");
    const [saved] = await until(p, "note_save");
    assert.ok(saved.revision);
    await noteHas(p, saved.id, "Fresh text of the smoke test");
  },
  async "notes: [[ completes, and following a missing link creates the note"(p) {
    await notebook(p);
    await newNote(p);
    await p.keyboard.type("See [[Bast");
    await p.locator(".cm-tooltip-autocomplete li", { hasText: "Bastion" }).first().waitFor();
    // CodeMirror ignores Enter right after opening the list.
    await p.waitForTimeout(150);
    await p.keyboard.press("Enter");
    const [{ id }] = await until(p, "note_save");
    await noteHas(p, id, "[[Bastion]]");
    await p.keyboard.press("Control+End");
    await p.keyboard.type(" and [[Brand new page]] here");
    await p.keyboard.press("Enter");
    await p.waitForTimeout(300);
    const before = (await args(p, "note_create")).length;
    await editor(p).getByText("Brand new page").click({ modifiers: ["Control"] });
    const created = (await until(p, "note_create", before + 1)).at(-1);
    assert.equal(created.name, "Brand new page");
  },
  async "notes: renaming updates the links"(p) {
    await notebook(p);
    await treeItem(p, "Bastion").click();
    await editor(p).waitFor();
    await treeItem(p, "Bastion").click({ button: "right" });
    await p.getByRole("menuitem", { name: "Rename" }).click();
    const input = p.getByRole("textbox", { name: "New name of Bastion" });
    await input.fill("Jump server");
    await input.press("Enter");
    await p.getByRole("button", { name: "Update links" }).click();
    const [rename] = await until(p, "notes_rename");
    assert.deepEqual([rename.name, rename.updateLinks], ["Jump server", true]);
    await noteHas(p, "Welcome", "[[Jump server]]");
    await treeItem(p, "Jump server").waitFor();
  },
  async "notes: backlinks and mentions open the other note"(p) {
    await notebook(p);
    await openText(p, "Larkspur rollout");
    const linked = await inspector(p, "Backlinks");
    await linked.getByText("Ana Lima").first().waitFor();
    await linked.getByRole("button", { name: "Turn the mention in Fernanda Rocha into a link" }).click();
    await noteHas(p, "Fernanda Rocha", "[[Larkspur rollout]]");
    await linked.getByText("2026-11-18").first().waitFor();
  },
  async "notes: the live preview hides the marks except on the line of the cursor"(p) {
    await notebook(p);
    await newNote(p);
    await p.keyboard.type("This is **important** text");
    await p.keyboard.press("Enter");
    await p.keyboard.type("other line");
    await p.waitForTimeout(200);
    const first = () => p.evaluate(() => [...document.querySelectorAll(".cm-line")].find((l) => l.checkVisibility() && l.textContent.includes("important"))?.textContent);
    assert.equal(await first(), "This is important text");
    await p.keyboard.press("ArrowUp");
    await p.waitForTimeout(200);
    assert.equal(await first(), "This is **important** text");
  },
  async "notes: a click on the checkbox changes the task"(p) {
    await notebook(p);
    await openText(p, "Restart Nginx");
    const box = editor(p).getByRole("checkbox", { name: "Mark task" }).first();
    await box.scrollIntoViewIfNeeded();
    assert.equal(await box.isChecked(), false);
    await box.click();
    await noteHas(p, "Restart Nginx", "- [x] Check the configuration");
  },
  async "notes: an edit from another device merges, and one on the same line asks"(p) {
    await notebook(p);
    await newNote(p);
    await p.keyboard.type("first line\nsecond line\nthird line");
    const { id } = (await until(p, "note_save"))[0];
    await noteHas(p, id, "third line");
    const remote = (from, to) => p.evaluate(([i, a, b]) => {
      const { notes } = globalThis.__mock;
      notes.remoteEdit(i, notes.get(i).body.replace(a, b));
    }, [id, from, to]);
    await p.keyboard.type(" typed here");
    await remote("first line", "first line from afar");
    await noteHas(p, id, "typed here");
    assert.match(await noteBody(p, id), /first line from afar[^]*third line typed here/);
    await p.keyboard.type(" mine");
    await remote("third line typed here", "third line theirs");
    const alert = p.getByRole("alert").filter({ hasText: "also changed on another device" });
    await alert.waitFor();
    assert.match(await noteBody(p, id), /theirs/, "nothing may be replaced before the answer");
    await alert.getByRole("button", { name: "Keep mine" }).click();
    await noteHas(p, id, "third line typed here mine");
  },
  async "notes: locking with text not saved yet does not lose it"(p) {
    await notebook(p);
    await openText(p, "Bastion");
    await editor(p).click();
    await p.keyboard.press("Control+End");
    await p.keyboard.type(" typed before locking");
    await p.evaluate(() => globalThis.__mock.emit("vault:changed", { state: "locked", keychainAvailable: true, keychainEnabled: false }));
    await p.locator("input[type=password]").waitFor();
    assert.ok(!(await noteBody(p, "Bastion")).includes("typed before locking"));
    assert.equal(await p.getByText("The only machine reachable").count(), 0, "the text of the notes leaves the page");
    await p.locator("input[type=password]").fill("right");
    await p.keyboard.press("Enter");
    await noteHas(p, "Bastion", "typed before locking");
  },
  async "notes: the search shows the line and opens the note"(p) {
    await notebook(p);
    await p.keyboard.press("Control+Shift+P");
    await p.getByRole("textbox", { name: "Search in the notes" }).fill('tag:runbook "error rate"');
    await until(p, "notes_search");
    await p.getByText("1 note", { exact: true }).waitFor();
    await p.locator("aside").getByText("error rate").first().click();
    await editor(p).waitFor();
    await p.getByRole("tab", { name: /Restart Nginx/ }).waitFor();
  },
  async "notes: the daily note is created once, from the template"(p) {
    await notebook(p);
    await p.keyboard.press("Control+Shift+A");
    const [created] = await until(p, "note_create");
    const today = await p.evaluate(() => {
      const d = new Date();
      return [d.getFullYear(), d.getMonth() + 1, d.getDate()].map((n) => String(n).padStart(2, "0")).join("-");
    });
    assert.equal(created.name, today);
    await noteHas(p, today, "## Pending");
    assert.ok((await noteBody(p, today)).includes(`# ${today}`), "the template variables are replaced");
    await closeTab(p, today);
    await p.keyboard.press("Control+Shift+A");
    await p.getByRole("tab", { name: new RegExp(today) }).waitFor();
    assert.equal((await args(p, "note_create")).length, 1);
  },
  async "notes: canvas creates, moves, connects and undoes"(p) {
    await notebook(p);
    await p.getByRole("button", { name: "More actions" }).first().click();
    await p.getByRole("menuitem", { name: "New canvas" }).click();
    const id = "Untitled canvas";
    const board = p.getByRole("application", { name: /^Canvas/ });
    await board.waitFor();
    if (await p.evaluate(() => document.activeElement?.tagName === "INPUT")) await p.keyboard.press("Enter");
    const doc = async () => JSON.parse(await noteBody(p, id));
    const settled = (test) => p.waitForFunction(([i, t]) => new Function("d", `return ${t}`)(JSON.parse(globalThis.__mock.notes.get(i).body)), [id, test], { timeout: 8000 }).catch(async () => assert.fail(`${test}: ${await noteBody(p, id)}`));
    const area = await board.boundingBox();
    await p.mouse.dblclick(area.x + 200, area.y + 200);
    // The focus a tab asks for on opening may arrive when the card is already being edited.
    await p.evaluate(() => {
      const tabs = document.querySelector("#app").__vue_app__.config.globalProperties.$pinia._s.get("tabs");
      tabs.focusLeaf(tabs.activeLeaf.id, true);
      return new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => done())));
    });
    await p.keyboard.type("First card");
    await p.keyboard.press("Escape");
    await p.mouse.dblclick(area.x + 600, area.y + 420);
    await p.keyboard.type("Second card");
    await p.keyboard.press("Escape");
    await settled("d.nodes.map((n) => n.text).join() === 'First card,Second card'");
    const start = (await doc()).nodes[0];
    const card = await p.locator(`[data-node="${start.id}"]`).first().boundingBox();
    await p.mouse.move(card.x + 60, card.y + card.height - 12);
    await p.mouse.down();
    await p.mouse.move(card.x + 60, card.y + card.height + 60, { steps: 6 });
    await p.mouse.up();
    await settled(`d.nodes.find((n) => n.id === "${start.id}").y > ${start.y}`);
    await board.press("Control+a");
    await p.getByRole("button", { name: "Connect the two cards" }).click();
    await settled("d.edges.length === 1");
    await p.getByRole("button", { name: "Undo", exact: true }).click();
    await settled("d.edges.length === 0");
    await p.getByRole("button", { name: "Undo", exact: true }).click();
    await settled(`d.nodes.find((n) => n.id === "${start.id}").y === ${start.y}`);
  },
  async "notes: the graph opens a note, also from its list"(p) {
    await notebook(p);
    await p.keyboard.press("Control+Alt+G");
    await until(p, "notes_graph");
    await p.getByRole("button", { name: "Show as a list" }).click();
    await p.getByLabel("Search in the list").fill("Bastion");
    await p.getByRole("option", { name: /^Bastion/ }).click();
    await editor(p).waitFor();
    await p.getByText("The only machine reachable").first().waitFor();
  },
  async "notes: a base shows a table and changes view"(p) {
    await notebook(p);
    await treeItem(p, "Runbooks").last().click();
    const [first] = await until(p, "notes_base_query");
    assert.match(first.source, /hasTag/);
    await p.getByRole("columnheader", { name: /Hours/ }).first().waitFor();
    await p.getByText("Restore a backup").first().waitFor();
    assert.equal(await p.getByText("Larkspur rollout").count(), 0, "only the runbooks");
  },
  async "notes: import from Obsidian compares, cancels and imports"(p) {
    const dialog = p.getByRole("dialog");
    await notebook(p);
    await p.getByRole("button", { name: "Notebook: Infrastructure" }).click();
    await p.getByRole("menuitem", { name: "Import", exact: true }).click();
    await dialog.getByRole("button", { name: /^Obsidian/ }).click();
    await dialog.getByLabel("Vault", { exact: true }).click();
    await p.getByRole("option", { name: /Work vault/ }).click();
    await dialog.getByText(/^Found: /).waitFor();
    const run = dialog.getByRole("button", { name: "Import", exact: true });
    await run.click();
    await until(p, "obsidian_import");
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await until(p, "op_cancel");
    await run.click();
    await dialog.getByText(/^Imported: /).waitFor();
    assert.deepEqual((await args(p, "obsidian_import")).at(-1).options.notebookId, null);
    await dialog.getByRole("button", { name: "Open notebook" }).click();
    await treeItem(p, "Networks").waitFor();
  },
  async "notes: a pasted image becomes an attachment"(p) {
    await notebook(p);
    await newNote(p);
    const id = await p.evaluate(() => globalThis.__mock.notes.list().at(-1).id);
    await p.evaluate(async () => {
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = 8;
      const blob = await new Promise((done) => canvas.toBlob(done));
      const data = new DataTransfer();
      data.items.add(new File([blob], "image.png", { type: "image/png" }));
      [...document.querySelectorAll(".cm-content")].find((e) => e.checkVisibility()).dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
    });
    await until(p, "note_file_add");
    await noteHas(p, id, "![[");
    const files = await p.evaluate(() => globalThis.__mock.notes.files());
    assert.equal(files.at(-1).mime, "image/png");
    await p.locator(".cm-content:visible img:not(.cm-widgetBuffer)").first().waitFor();
  },
  async "import: chooses among WinSCP sessions and DBeaver databases"(p) {
    const dialog = p.getByRole("dialog");
    const start = async (name) => {
      await p.keyboard.press("Control+K");
      await p.keyboard.type(name);
      await dialog.getByRole("option", { name: /^Import/ }).click();
      await dialog.getByRole("button", { name: new RegExp(`^${name}`, "i") }).click();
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
  async "import: one button, the source is chosen inside and can be changed"(p) {
    const dialog = p.getByRole("dialog");
    await p.getByRole("button", { name: "Import", exact: true }).click();
    await dialog.getByRole("listitem").first().waitFor();
    assert.equal(await dialog.getByRole("listitem").count(), 3, "only what makes sense in the deck");
    await dialog.getByRole("button", { name: /^WinSCP/ }).click();
    await dialog.getByRole("checkbox").first().waitFor();
    await dialog.getByRole("button", { name: "Back" }).click();
    await p.waitForFunction(() => document.activeElement?.textContent.includes("WinSCP"));
    // Behind the dialog the page is dimmed.
    const scrim = await p.evaluate(() => getComputedStyle(document.querySelector(".scrim")).backgroundColor);
    assert.match(scrim, /0\.\d+\)$/);
    await p.keyboard.press("Escape");
    await dialog.waitFor({ state: "detached" });
  },
  async "notes: the size of the text changes and is kept"(p) {
    await notebook(p);
    await openNote(p, "Web servers");
    const size = () => editor(p).evaluate((el) => getComputedStyle(el).fontSize);
    assert.equal(await size(), "14px");
    await editor(p).click();
    await p.keyboard.press("Control+=");
    await p.getByRole("button", { name: "Larger text" }).click();
    assert.equal(await size(), "16px");
    assert.equal((await until(p, "preferences_set", 2)).at(-1).value.notesFontSize, 16);
    await editor(p).click();
    await p.keyboard.press("Control+0");
    assert.equal(await size(), "14px");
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
  async "remote access: a group, and a desktop filled in from a .rdp file"(p) {
    const dialog = p.getByRole("dialog");
    await p.locator("aside").getByText("Remote access", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: "New group" }).click();
    await dialog.locator("input").first().fill("Branches");
    await dialog.getByRole("button", { name: "Save" }).click();
    const [group] = await until(p, "entity_save");
    assert.equal(group.value.scope, "remote");
    await p.locator("aside").getByText("Branches", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: "New remote desktop in this group" }).click();
    await dialog.getByLabel("Protocol").click();
    await p.getByRole("option", { name: /VNC/ }).click();
    await dialog.getByText("VNC isn't encrypted").waitFor();
    assert.equal(await dialog.getByLabel("Port").inputValue(), "5900");
    await dialog.getByRole("button", { name: "Import .rdp file" }).click();
    await dialog.getByText(/Filled in from/).waitFor();
    assert.equal(await dialog.getByText("VNC isn't encrypted").count(), 0);
    await dialog.getByRole("button", { name: "Save" }).click();
    const { kind, value } = (await until(p, "entity_save", 2))[1];
    assert.equal(kind, "remoteDesktop");
    assert.deepEqual([value.protocol, value.address, value.port, value.name], ["rdp", "accounting.example.com", 3390, "accounting"]);
    assert.ok(value.groupId);
    await p.locator("aside").getByText("accounting", { exact: true }).waitFor();
  },
  async "remote access: the host prefills the tunnel and its card opens the screen"(p) {
    await p.locator("article", { hasText: "monitoring" }).first().click({ button: "right" });
    await p.getByRole("menuitem", { name: "Add remote desktop" }).click();
    const dialog = p.getByRole("dialog");
    assert.equal(await dialog.getByLabel("Address").inputValue(), "127.0.0.1");
    assert.match(await dialog.getByLabel("Connect through").innerText(), /monitoring/);
    await p.keyboard.press("Escape");
    await dialog.waitFor({ state: "detached" });
    await card(p, "monitoring", "Open remote access of monitoring");
    const [opened] = await until(p, "desktop_open");
    assert.equal(opened.connectionId, "r-mon");
  },
  async "remote access: a serial connection without a port asks for one and connects"(p) {
    await p.locator("aside").getByText("router console", { exact: true }).dblclick();
    await p.getByText("The serial port isn't available").waitFor();
    await p.getByRole("button", { name: "Choose port" }).click();
    const dialog = p.getByRole("dialog");
    await dialog.getByLabel("Port on this computer").click();
    await p.getByRole("option", { name: /COM3/ }).click();
    await dialog.getByRole("button", { name: "Save" }).click();
    await until(p, "terminal_open", 2);
    assert.deepEqual(await args(p, "serial_port_set"), [{ connectionId: "t-router", port: "COM3" }]);
    await dialog.waitFor({ state: "detached" });
    await p.getByText("The serial port isn't available").waitFor({ state: "detached" });
    await p.locator(".xterm").first().click();
    await p.keyboard.type("show version\r");
    await until(p, "terminal_write");
    assert.equal((await args(p, "terminal_history_add")).length, 0);
    // The panel has neither a history nor blocks here.
    await p.getByRole("button", { name: /^Snippets, keys/ }).first().click();
    assert.equal(await p.getByRole("tab", { name: "History" }).count(), 0);
  },
  async "remote access: deleting a Telnet connection closes its terminal"(p) {
    await p.locator("aside").getByText("core-switch", { exact: true }).dblclick();
    await until(p, "terminal_open");
    await p.locator("aside").getByText("core-switch", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: "Delete" }).click();
    await p.getByRole("dialog").getByRole("button", { name: "Delete" }).click();
    await p.locator("[data-renderer]").waitFor({ state: "detached" });
    await until(p, "terminal_close");
  },
  async "hosts: X11 says what to install when there is no server"(p) {
    await p.locator("article", { hasText: "web-01" }).first().click({ button: "right" });
    await p.getByRole("menuitem", { name: "Edit" }).click();
    const dialog = p.getByRole("dialog");
    await dialog.getByLabel(/X11/).click();
    await dialog.getByText("No X server answered on this computer").waitFor();
    await dialog.getByRole("button", { name: "Save" }).click();
    assert.equal((await until(p, "entity_save"))[0].value.x11, true);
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
  async "terminal: Ctrl+V pastes an image as the path of a file"(p) {
    await p.keyboard.press("Control+Shift+T");
    await until(p, "terminal_open");
    await p.waitForTimeout(400);
    await p.evaluate(() => globalThis.__mock.copyFiles(["C:\\Users\\Ana Maria\\image-1.png"]));
    await p.keyboard.press("Control+V");
    const [write] = await until(p, "terminal_write");
    assert.equal(write.data, '"C:\\Users\\Ana Maria\\image-1.png"');
    assert.equal((await args(p, "terminal_send_files")).length, 0);
  },
  async "terminal: on a host the image is sent first"(p) {
    await terminal(p);
    await p.evaluate(() => globalThis.__mock.copyFiles(["C:\\tmp\\shot one.png"]));
    await p.keyboard.press("Control+V");
    const [write] = await until(p, "terminal_write");
    assert.equal((await args(p, "terminal_send_files"))[0].hostId, "h-web1");
    assert.equal(write.data, "'/home/deck/.cache/hostdeck/inbox/1f2e3d4c-shot one.png'");
  },
  async "terminal: a program with bracketed paste takes several lines and Shift+Enter"(p) {
    await terminal(p);
    await p.keyboard.press("Shift+Enter");
    assert.equal((await until(p, "terminal_write")).at(-1).data, "\r");
    await p.keyboard.type("agent\r");
    await p.waitForTimeout(300);
    const before = (await args(p, "terminal_write")).length;
    await p.keyboard.press("Shift+Enter");
    assert.equal((await until(p, "terminal_write", before + 1)).slice(before).map((w) => w.data).join(""), "\n");
    await p.evaluate(() => {
      const data = new DataTransfer();
      data.setData("text/plain", "one\ntwo\n");
      document.querySelector(".xterm-helper-textarea").dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
    });
    const pasted = (await until(p, "terminal_write", before + 2)).at(-1).data;
    assert.equal(pasted, "\x1b[200~one\rtwo\r\x1b[201~");
    assert.equal(await p.getByRole("dialog").count(), 0);
  },
  async "terminal: files dropped from the system arrive as paths"(p) {
    await p.keyboard.press("Control+Shift+T");
    await until(p, "terminal_open");
    await p.waitForTimeout(400);
    const box = await p.locator("[data-renderer]").first().boundingBox();
    await p.evaluate(([x, y]) => {
      const position = { x: x * devicePixelRatio, y: y * devicePixelRatio };
      globalThis.__mock.emit("tauri://drag-over", { position });
    }, [box.x + 80, box.y + 80]);
    await p.locator("[data-test=terminal-drop]").waitFor();
    await p.evaluate(([x, y]) => {
      const position = { x: x * devicePixelRatio, y: y * devicePixelRatio };
      globalThis.__mock.emit("tauri://drag-drop", { paths: ["C:\\tmp\\a.png", "C:\\tmp\\b c.png"], position });
    }, [box.x + 80, box.y + 80]);
    const [write] = await until(p, "terminal_write");
    assert.equal(write.data, 'C:\\tmp\\a.png "C:\\tmp\\b c.png"');
    assert.equal(await p.locator("[data-test=terminal-drop]").count(), 0);
  },
  async "terminals: a profile is created, becomes the default and opens"(p) {
    const dialog = p.getByRole("dialog");
    await rail(p, "Terminal");
    await p.getByText("Git Bash", { exact: true }).waitFor();
    await p.getByRole("button", { name: "New profile" }).click();
    await dialog.locator("input").first().fill("Work");
    await dialog.getByRole("button", { name: "Add variable" }).click();
    await dialog.getByRole("textbox", { name: "Name", exact: true }).last().fill("1BAD");
    assert.ok(await dialog.getByRole("button", { name: "Save" }).isDisabled(), "a name no shell accepts");
    await dialog.getByRole("textbox", { name: "Name", exact: true }).last().fill("APP_ENV");
    await dialog.getByRole("textbox", { name: "Value", exact: true }).fill("dev");
    await shot(p, "term-profile");
    await dialog.getByRole("button", { name: "Save" }).click();
    await dialog.waitFor({ state: "detached" });
    const saved = (await args(p, "preferences_set")).at(-1).value.terminalProfiles[0];
    assert.deepEqual([saved.name, saved.env], ["Work", { APP_ENV: "dev" }]);
    await p.locator("li", { hasText: "Work" }).getByRole("button", { name: "Use as default" }).click();
    await until(p, "preferences_set", 2);
    await shot(p, "term-profiles");
    await p.keyboard.press("Control+Shift+T");
    const [open] = await until(p, "terminal_open");
    assert.ok([null, saved.id].includes(open.source.profile), "the default is resolved in the core");
    await rail(p, "Terminal");
    await p.getByRole("button", { name: /Git Bash/ }).click();
    assert.equal((await until(p, "terminal_open", 2))[1].source.profile, "gitbash");
  },
  async "terminals: blocks are selected, copied, filtered and bookmarked"(p) {
    await local(p);
    await p.keyboard.type("ls\r");
    await until(p, "terminal_history_add");
    // What is typed before the prompt comes back is not recorded.
    await p.waitForTimeout(300);
    await p.keyboard.type("fail\r");
    await until(p, "terminal_history_add", 2);
    await p.waitForTimeout(400);
    await p.keyboard.press("Alt+ArrowUp");
    const bar = p.getByRole("toolbar", { name: "Command actions" });
    await bar.waitFor();
    assert.match(await bar.innerText(), /exit 1/i);
    await shot(p, "term-blocks");
    await p.keyboard.press("Control+Shift+G");
    assert.match((await until(p, "plugin:clipboard-manager|write_text")).at(-1).text, /^error: 2 tests failed\n {2}src/);
    await p.keyboard.press("Control+Alt+B");
    await bar.getByRole("button", { name: "Remove bookmark" }).waitFor();
    await bar.getByRole("button", { name: "Filter output" }).click();
    await p.keyboard.type("blocks.ts");
    await p.getByText("1 of 2").waitFor();
    await shot(p, "term-filter");
    await p.keyboard.press("Escape");
    await bar.getByRole("button", { name: "Run again" }).click();
    assert.deepEqual((await until(p, "terminal_history_add", 3)).map((h) => h.command), ["ls", "fail", "fail"]);
  },
  async "terminals: the command stays in view above a long output"(p) {
    await local(p);
    await p.keyboard.type("flood\r");
    await p.waitForTimeout(700);
    await p.locator("[data-renderer] .xterm").hover();
    await p.mouse.wheel(0, -600);
    const sticky = p.locator("[data-test=sticky-command]");
    await sticky.waitFor();
    assert.match(await sticky.innerText(), /flood/);
    await shot(p, "term-sticky");
    await sticky.click();
    await sticky.waitFor({ state: "detached" });
  },
  async "terminals: a file in the output opens in the editor"(p) {
    await local(p);
    await p.keyboard.type("fail\r");
    await p.waitForTimeout(400);
    // Third row: "  src/lib/blocks.ts:42:7".
    const box = await p.locator(".xterm-screen").boundingBox();
    const { rows } = (await args(p, "terminal_open"))[0].size;
    const y = box.y + (box.height / rows) * 2.5;
    await p.keyboard.down("Control");
    await p.mouse.move(box.x + 60, y);
    await p.waitForTimeout(300);
    await p.mouse.move(box.x + 64, y);
    await p.waitForTimeout(100);
    await p.mouse.click(box.x + 64, y);
    await p.keyboard.up("Control");
    assert.equal((await until(p, "terminal_file"))[0].path, "src/lib/blocks.ts");
    await p.locator(".cm-content").waitFor();
  },
  async "terminals: the input editor completes, suggests, searches and sends"(p) {
    await local(p);
    await p.keyboard.type("git status\r");
    await p.waitForTimeout(300);
    await p.keyboard.press("Control+Shift+K");
    const input = p.locator("[data-test=terminal-input] .cm-content");
    await input.waitFor();
    await input.click();
    const text = () => input.evaluate((el) => [...el.querySelectorAll(".cm-line")].map((l) => [...l.childNodes].filter((n) => !/cm-(ghost|placeholder|widgetBuffer)/.test(n.className ?? "")).map((n) => n.textContent).join("")).join("\n"));
    await p.keyboard.type("git st");
    await p.locator(".cm-ghost", { hasText: "atus" }).waitFor();
    await shot(p, "term-input");
    await p.keyboard.press("ArrowRight");
    assert.equal(await text(), "git status");
    await p.keyboard.press("Control+C");
    await p.keyboard.type("cd my");
    await p.keyboard.press("Tab");
    await p.waitForTimeout(300);
    assert.equal(await text(), "cd 'my notes\\'");
    await p.keyboard.press("Control+C");
    await p.keyboard.type("git checkout ");
    await p.keyboard.press("Tab");
    await p.locator(".cm-tooltip-autocomplete").waitFor();
    await shot(p, "term-complete");
    await p.keyboard.press("Escape");
    await p.keyboard.press("Control+C");
    await p.keyboard.press("Control+R");
    await p.keyboard.type("stat");
    await shot(p, "term-search");
    await p.keyboard.press("Enter");
    assert.equal(await text(), "git status");
    const before = (await args(p, "terminal_write")).length;
    await p.keyboard.press("Enter");
    const sent = (await until(p, "terminal_write", before + 1)).slice(before).map((w) => w.data).join("");
    await p.waitForTimeout(200);
    assert.match(sent, /^git status/);
    assert.equal(await text(), "");
    // A program that keeps running takes the keys and the space back.
    await p.keyboard.type("sleep 3");
    await p.keyboard.press("Enter");
    await input.waitFor({ state: "detached" });
    await input.waitFor();
  },
  async "terminals: typing goes to every terminal of the tab"(p) {
    await local(p);
    await p.keyboard.press("Control+Shift+D");
    await until(p, "terminal_open", 2);
    await p.waitForTimeout(500);
    await p.keyboard.press("Control+Shift+U");
    await p.keyboard.type("x");
    await p.waitForTimeout(200);
    const writes = (await args(p, "terminal_write")).filter((w) => w.data === "x");
    assert.equal(new Set(writes.map((w) => w.id)).size, 2);
    assert.equal(writes.length, 2, "and does not echo back");
    await shot(p, "term-sync");
  },
  async "terminals: a closed tab comes back, and tabs can go to the side"(p) {
    await local(p);
    await closeTab(p, "hostdeck");
    await until(p, "terminal_close");
    await p.keyboard.press("Control+Shift+Z");
    const again = (await until(p, "terminal_open", 2))[1];
    assert.equal(again.source.cwd, "C:\\Users\\alex\\hostdeck");
    await p.keyboard.press("Control+Comma");
    await p.getByRole("switch", { name: "Tabs on the side" }).click();
    await p.waitForTimeout(400);
    await shot(p, "term-vertical");
    assert.equal((await args(p, "preferences_set")).at(-1).value.verticalTabs, true);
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
  async "database: Redis key read with the command of its type"(p) {
    await p.locator("aside").getByText("cache", { exact: true }).dblclick();
    for (const name of ["db3", /^keys/i]) {
      await p.getByRole("treeitem", { name }).last().click();
      await p.keyboard.press("ArrowRight");
      await p.waitForTimeout(200);
    }
    await p.getByRole("treeitem", { name: /cart:1042/ }).last().dblclick();
    const [executed] = await until(p, "db_execute");
    assert.equal(executed.sql, 'SELECT 3\nHGETALL "cart:1042"');
    await p.locator("canvas").first().waitFor();
    assert.equal(await p.getByRole("button", { name: /format/i }).count(), 0, "Redis commands are not SQL");
    // Only the line under the cursor.
    await p.locator(".cm-content").last().click();
    await p.keyboard.press("Control+End");
    await p.keyboard.press("Control+Enter");
    const all = await until(p, "db_execute", 2);
    assert.equal(all[1].sql, 'HGETALL "cart:1042"');
  },
  async "database: the MongoDB address gives its password to the vault"(p) {
    await p.locator("aside").getByText("catalog", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: /^edit/i }).click();
    const dialog = p.getByRole("dialog");
    // Typed in the address, it takes the form to the connection string.
    await dialog.getByLabel("Address").fill("mongodb://ana:s3cret@mongo.example.com/shop");
    await dialog.getByLabel("Address").blur();
    assert.equal(await dialog.getByLabel("Connection string", { exact: true }).last().inputValue(), "mongodb://mongo.example.com/shop");
    await dialog.locator("button[type=submit]").click();
    const saved = JSON.stringify(await until(p, "entity_save"));
    assert.ok(saved.includes("mongodb://mongo.example.com/shop") && !saved.includes("s3cret@"), saved);
  },
  async "database: a new MongoDB starts from the connection string"(p) {
    await p.locator("aside").first().getByRole("button", { name: "Add" }).click();
    await p.getByRole("menuitem", { name: "New database" }).click();
    const dialog = p.getByRole("dialog");
    await dialog.getByLabel("Type").click();
    await p.getByRole("option", { name: "MongoDB" }).click();
    await dialog.getByLabel("Name", { exact: true }).fill("atlas");
    const uri = dialog.getByRole("textbox", { name: "Connection string" });
    await uri.fill("h:27017");
    await dialog.locator("button[type=submit]").click();
    await dialog.getByText("Start with mongodb://").waitFor();
    await uri.fill("mongodb+srv://ana:p%40ss@cluster0.example.net/shop?retryWrites=true");
    await shot(p, "mongo-uri");
    await dialog.locator("button[type=submit]").click();
    const [{ value }] = await until(p, "entity_save");
    assert.deepEqual([value.address, value.username], ["mongodb+srv://cluster0.example.net/shop?retryWrites=true", "ana"]);
    assert.equal((await args(p, "secret_set"))[0].value, "p@ss");
    // Server and port, from what the string says.
    await p.locator("aside").getByText("atlas", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: /^edit/i }).click();
    await uri.fill("mongodb://db.local:27018/shop");
    await dialog.getByRole("tab", { name: "Server and port" }).click();
    assert.deepEqual([await dialog.getByLabel("Address").inputValue(), await dialog.getByLabel("Port").inputValue()], ["db.local", "27018"]);
  },
  async "hosts: order by dragging, by keyboard and back to the names"(p) {
    const side = p.locator("aside").first();
    const row = (key) => side.locator(`[data-key='${key}']`);
    const loose = () => side.locator("[data-key='h:h-bastion'], [data-key='h:h-ftp'], [data-key='h:h-dev']").evaluateAll((all) => all.map((x) => x.dataset.key.slice(4)).join());
    const drag = async (from, to, at, end = true) => {
      const [a, b] = [await row(from).boundingBox(), await row(to).boundingBox()];
      await p.mouse.move(a.x + 60, a.y + 13);
      await p.mouse.down();
      await p.mouse.move(b.x + 60, b.y + b.height * at, { steps: 8 });
      if (end) await p.mouse.up();
    };
    assert.equal(await loose(), "bastion,ftp,dev");
    await drag("h:h-dev", "h:h-bastion", 0.2, false);
    await shot(p, "sidebar-drag");
    await p.mouse.up();
    await p.waitForFunction(() => globalThis.__mock.args("entity_save").length === 1);
    assert.equal(await loose(), "dev,bastion,ftp");
    // The deck follows.
    const cards = await p.locator("main article, article").evaluateAll((all) => all.map((x) => x.ariaLabel));
    assert.ok(cards.indexOf("vm-local") < cards.indexOf("hosted-site"), cards.join());
    await row("h:h-dev").focus();
    await p.keyboard.press("Alt+ArrowDown");
    await p.waitForFunction(() => document.activeElement?.previousElementSibling?.dataset.key === "h:h-bastion");
    assert.equal(await loose(), "bastion,dev,ftp");
    // Into a group; the click that ends the drag does not close it.
    await drag("h:h-ftp", "g:g-internal", 0.5);
    await p.waitForFunction(() => globalThis.__mock.args("entity_save").some((a) => a.value.id === "h-ftp" && a.value.groupId === "g-internal"));
    assert.equal(await row("g:g-internal").getAttribute("aria-expanded"), "true");
    // A host does not go into the databases.
    const saves = (await args(p, "entity_save")).length;
    await drag("h:h-dev", "g:g-bi", 0.5);
    await p.waitForTimeout(200);
    assert.equal((await args(p, "entity_save")).length, saves);
    await drag("g:g-internal", "g:g-shop", 0.1);
    await p.waitForFunction((n) => globalThis.__mock.args("entity_save").length > n, saves);
    const groups = await side.locator("[data-key='g:g-internal'], [data-key='g:g-shop']").evaluateAll((all) => all.map((x) => x.dataset.key));
    assert.deepEqual(groups, ["g:g-internal", "g:g-shop"]);
    await row("s:hosts").click({ button: "right" });
    await p.getByRole("menuitem", { name: "Sort by name" }).click();
    await p.waitForFunction(() => globalThis.__mock.args("entity_save").at(-1).value.sort === 0);
  },
  async "window: tooltips beside the bar"(p) {
    const tip = p.getByRole("tooltip", { includeHidden: true });
    await p.getByRole("navigation").first().getByRole("button", { name: "Snippets" }).hover();
    await tip.waitFor();
    assert.equal(await tip.textContent(), "Snippets");
    await p.waitForTimeout(200);
    await shot(p, "tip-rail");
    // The neighbour shows at once, and there is only one.
    await p.getByRole("navigation").first().getByRole("button", { name: "Preferences" }).hover();
    await p.waitForTimeout(200);
    assert.match(await tip.textContent(), /^PreferencesCtrl/);
    await shot(p, "tip-rail-combo");
    await p.locator("[data-key='h:h-bastion']").hover();
    await p.waitForTimeout(500);
    assert.match(await tip.textContent(), /bastion.*alex@bastion.example.com/);
    await shot(p, "tip-row");
    await p.keyboard.press("Escape");
    await tip.waitFor({ state: "detached" });
  },
  async "api: copies the key and the value of a line of the response"(p) {
    await apiRequest(p, "List orders");
    await sendButton(p).click();
    const line = p.locator(".cm-line", { hasText: /^\s*"[^"]+": / }).first();
    await line.waitFor();
    const text = (await line.textContent()).trim();
    const key = /^"([^"]+)"/.exec(text)[1];
    const copied = async (name, n) => {
      await line.click({ button: "right", position: { x: 60, y: 8 } });
      await p.getByRole("menuitem", { name, exact: true }).waitFor();
      if (n === 1) await shot(p, "json-menu");
      await p.getByRole("menuitem", { name, exact: true }).click();
      return (await until(p, "plugin:clipboard-manager|write_text", n)).at(-1).text;
    };
    assert.equal(await copied("Copy key", 1), key);
    const value = await copied("Copy value", 2);
    const whole = await copied("Copy", 3);
    assert.ok(whole.startsWith(`"${key}": `) && whole.includes(value.slice(0, 10)), whole);
  },
  async "api: environments come from other programs"(p) {
    await apis(p, "Environments");
    await p.getByRole("button", { name: "Import environments" }).click();
    const dialog = p.getByRole("dialog");
    await dialog.getByText("Hoppscotch").waitFor();
    await shot(p, "environment-import");
    await dialog.getByRole("tab", { name: "Text or address" }).click();
    await dialog.getByRole("textbox").fill("BASE=https://sandbox\nTOKEN=abc");
    await dialog.getByRole("button", { name: "Read" }).click();
    await dialog.getByLabel("Available in").click();
    await p.getByRole("option", { name: "Shop API" }).click();
    await dialog.getByRole("button", { name: "Import", exact: true }).click();
    assert.equal((await until(p, "api_import"))[0].options.collectionId, "a-shop");
    await dialog.getByRole("status").waitFor();
    await shot(p, "environment-imported");
    await dialog.getByRole("button", { name: "Close" }).last().click();
    await dialog.waitFor({ state: "detached" });
    // The one that came in is the one shown.
    assert.equal(await p.getByLabel("Name", { exact: true }).first().inputValue(), "Environment");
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
  async "update: downloads, asks before interrupting connections and restarts"(p) {
    await p.goto(`${BASE}?update`);
    await p.getByRole("button", { name: "Update 0.2.0" }).click();
    const dialog = p.getByRole("dialog");
    await dialog.getByText("search in the scrollback").waitFor();
    await dialog.getByRole("button", { name: "Download" }).click();
    const install = dialog.getByRole("button", { name: "Install and restart" });
    await install.click();
    const question = p.getByRole("dialog", { name: "Restart to update?" });
    await question.getByRole("button", { name: "Cancel" }).click();
    assert.equal((await args(p, "plugin:updater|install")).length, 0);
    await install.click();
    await question.getByRole("button", { name: "Install and restart" }).click();
    await until(p, "plugin:updater|install");
    await until(p, "update_restart");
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
    assert.deepEqual([run.call.body, run.call.values, run.hostIds.toSorted()], ["df -h {{path:/}}", { path: "/" }, ["h-web1", "h-web2"]]);
  },
  async "keys: search, reveal, codes and a value that did not sync"(p) {
    const shot = async (name) => process.env.SHOTS_DIR && (await p.screenshot({ path: `${process.env.SHOTS_DIR}/keys-${name}.png` }));
    const row = (name) => p.getByRole("listitem", { name, exact: true });
    await rail(p, "Keys");
    await row("Payment gateway").getByRole("button", { name: "Copy the value of Payment gateway" }).click();
    assert.deepEqual(await until(p, "secret_copy"), [{ id: "s-k-pay" }]);
    assert.equal((await args(p, "secret_reveal")).length + (await args(p, "credential_totp")).length, 0, "nothing is read without a request");
    await row("Payment gateway").getByRole("button", { name: "Show Webhook secret" }).click();
    await p.locator("[data-test=revealed]").getByText("example-secret").waitFor();
    await row("Payment gateway").getByRole("button", { name: "Show the one-time code of Payment gateway" }).click();
    await p.locator("[data-test=totp]").waitFor();
    await shot("revealed");
    // Another tab hides the pane: both have to be gone on the way back.
    await rail(p, "Deck");
    await rail(p, "Keys");
    assert.equal(await p.locator("[data-test=revealed], [data-test=totp]").count(), 0);
    await row("Mail sender").getByRole("button", { name: "Show Mail sender" }).click();
    await p.locator("[data-test=revealed]").waitFor();
    const vault = (state) => p.evaluate((s) => globalThis.__mock.emit("vault:changed", { state: s, keychainAvailable: true, keychainEnabled: false }), state);
    await vault("locked");
    await p.locator("[data-test=revealed]").waitFor({ state: "detached" });
    await vault("unlocked");
    await row("Mail sender").waitFor();
    assert.equal(await p.locator("[data-test=revealed]").count(), 0, "unlocking does not bring the value back");
    await row("Backup encryption key").getByRole("button", { name: "Show Backup encryption key" }).click();
    await p.getByRole("alert").getByText("This value isn't on this device").waitFor();
    await p.getByRole("alert").getByRole("button", { name: "Dismiss notice" }).click();

    await p.getByRole("navigation", { name: "Projects" }).getByRole("button", { name: /^Infrastructure/ }).click();
    await p.getByLabel("Search keys").fill("webhook");
    await p.getByRole("button", { name: "Show 1 from other projects" }).click();
    await row("Payment gateway").waitFor();
  },
  async "keys: saves the values in the vault and leaves no orphans"(p) {
    const dialog = p.getByRole("dialog");
    await rail(p, "Keys");
    await p.getByRole("button", { name: "New key", exact: true }).click();
    await dialog.getByLabel("Name").first().fill("Registry");
    await dialog.getByRole("button", { name: "Generate password" }).click();
    const generated = await dialog.locator("[data-test=generated]").filter({ hasText: /\S{24}/ }).textContent();
    await dialog.getByRole("button", { name: "Use this password" }).click();
    await dialog.getByRole("button", { name: "Add secret" }).click();
    await dialog.getByRole("group", { name: "Secret 1" }).getByLabel("Name").fill("Codes");
    await dialog.getByRole("group", { name: "Codes" }).getByLabel("Value").fill("one\ntwo");
    await dialog.getByLabel("One-time code key").fill("not a key!");
    await dialog.getByRole("button", { name: "Save" }).click();
    await dialog.getByText("This isn't a valid key").waitFor();
    assert.equal((await args(p, "secret_set")).length, 0, "nothing is written before the key is accepted");
    await dialog.getByLabel("One-time code key").fill("JBSWY3DPEHPK3PXP");
    await dialog.getByRole("button", { name: "Save" }).click();
    const [{ value: saved }] = await until(p, "entity_save");
    assert.deepEqual((await args(p, "secret_set")).map((a) => a.value), [generated, "JBSWY3DPEHPK3PXP", "one\ntwo"]);
    assert.ok(saved.secretId && saved.totpSecretId && saved.fields[0].secretId);
    assert.ok(![generated, "JBSWY", "two"].some((s) => JSON.stringify(saved).includes(s)));
    await dialog.waitFor({ state: "detached" });

    await p.getByRole("button", { name: "Edit Registry" }).click();
    await dialog.getByRole("button", { name: "Remove Codes" }).click();
    assert.equal((await args(p, "secret_delete")).length, 0);
    await dialog.getByRole("button", { name: "Save" }).click();
    assert.deepEqual(await until(p, "secret_delete"), [{ id: saved.fields[0].secretId }]);
  },
  async "keys: the palette copies with Enter and edits with Ctrl+Enter"(p) {
    const find = async (text) => {
      await p.keyboard.press("Control+K");
      await p.keyboard.type(text);
    };
    await find("github deploy");
    await p.getByRole("dialog").getByText("Copy value").waitFor();
    await p.keyboard.press("Enter");
    assert.deepEqual(await until(p, "secret_copy"), [{ id: "s-k-git" }]);
    await find("github deploy");
    await p.keyboard.press("Control+Enter");
    assert.equal(await p.getByRole("dialog", { name: "Edit key" }).getByLabel("Name").first().inputValue(), "GitHub deploy token");
  },
  async "keys: pasted in a terminal without entering the history"(p) {
    await terminal(p);
    await p.keyboard.press("Control+Shift+S");
    await p.getByRole("tab", { name: "Keys" }).click();
    await p.getByRole("textbox", { name: "Search keys" }).fill("github");
    if (process.env.SHOTS_DIR) await p.screenshot({ path: `${process.env.SHOTS_DIR}/keys-terminal.png` });
    await p.getByRole("button", { name: "Paste GitHub deploy token" }).click();
    const [paste] = await until(p, "terminal_paste_secret");
    assert.equal(paste.secretId, "s-k-git");
    await p.waitForTimeout(200);
    await p.keyboard.press("Enter");
    await p.waitForTimeout(300);
    await p.keyboard.type("ls\r");
    const kept = await until(p, "terminal_history_add");
    assert.deepEqual(kept.map((c) => c.command), ["ls"]);
    assert.equal((await args(p, "secret_reveal")).length, 0, "the value does not go through the interface");
  },
  async "keys: imports a protected export after asking for its password"(p) {
    const dialog = p.getByRole("dialog");
    await rail(p, "Keys");
    await p.getByRole("button", { name: "Import", exact: true }).click();
    await dialog.getByRole("button", { name: /^Bitwarden/ }).click();
    await dialog.getByRole("button", { name: "Choose file" }).click();
    await dialog.locator("input[type=password]").fill("nope");
    await p.keyboard.press("Enter");
    await dialog.locator("input[type=password][aria-invalid=true]").waitFor();
    await dialog.locator("input[type=password]").fill("demo");
    await p.keyboard.press("Enter");
    assert.ok(await dialog.getByRole("checkbox", { name: "Contract" }).isDisabled(), "a document cannot be chosen");
    if (process.env.SHOTS_DIR) await p.screenshot({ path: `${process.env.SHOTS_DIR}/import-bitwarden.png` });
    await dialog.getByRole("button", { name: "Import 2 items" }).click();
    assert.deepEqual((await until(p, "import_run"))[0].ids, ["c1", "c2"]);
    await p.getByRole("listitem", { name: "imported-c1" }).waitFor();
  },
  async "keys: fill a variable of a snippet"(p) {
    const dialog = p.getByRole("dialog");
    await rail(p, "Snippets");
    await p.getByRole("button", { name: "New snippet" }).click();
    await dialog.getByRole("textbox", { name: "Name" }).fill("Call the API");
    await dialog.getByRole("textbox", { name: "Command" }).fill("curl -H 'Authorization: {{KEY}}' {{url:localhost}}");
    await dialog.getByRole("combobox", { name: "Value of KEY" }).click();
    await p.getByRole("option", { name: "Payment gateway: Webhook secret" }).click();
    if (process.env.SHOTS_DIR) await p.screenshot({ path: `${process.env.SHOTS_DIR}/keys-snippet.png` });
    await dialog.getByRole("button", { name: "Save" }).click();
    const ref = { KEY: { credentialId: "k-pay", fieldId: "f-hook" } };
    assert.deepEqual((await until(p, "entity_save"))[0].value.credentials, ref);
    await p.getByRole("listitem").filter({ hasText: "Call the API" }).getByRole("button", { name: "Run" }).click();
    await dialog.getByText("web-01", { exact: true }).click();
    await dialog.locator("footer .btn-primary").click();
    await dialog.getByText("‹Payment gateway: Webhook secret›").waitFor();
    if (process.env.SHOTS_DIR) await p.screenshot({ path: `${process.env.SHOTS_DIR}/keys-snippet-run.png` });
    await dialog.getByRole("checkbox").click();
    await dialog.locator("footer .btn-primary").click();
    const [{ call }] = await until(p, "snippet_run");
    assert.deepEqual([call.values, call.credentials], [{ url: "localhost" }, ref]);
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
  async "palette: the shortcut that closes it does not reach the page"(p) {
    await p.evaluate(() => addEventListener("keydown", (e) => e.key === "k" && ((globalThis.__leaked ??= []).push(e.defaultPrevented))));
    await p.keyboard.press("Control+K");
    await p.getByRole("dialog").waitFor();
    await p.keyboard.press("Control+K");
    await p.getByRole("dialog").waitFor({ state: "detached" });
    assert.equal(await p.evaluate(() => globalThis.__leaked), undefined);
  },
  async "terminals: Alt+arrow without blocks belongs to the program"(p) {
    await terminal(p);
    await p.keyboard.press("Alt+ArrowUp");
    assert.equal((await until(p, "terminal_write"))[0].data, "\x1b[1;3A");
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
  async "desktop: draws, takes keys and mouse, and gives the keyboard back"(p) {
    await desktop(p, "monitoring desktop");
    // Without encryption it would say so; this one goes through a host.
    assert.equal(await p.getByText("This connection is not encrypted").count(), 0);
    const canvas = p.locator("[data-desktop=open] canvas");
    const at = await canvas.boundingBox();
    const middle = [at.x + at.width / 2, at.y + at.height / 2];
    await p.mouse.click(...middle);
    await p.waitForFunction(() => globalThis.__mock.desktop.state().pointer.x === 640 && globalThis.__mock.desktop.state().pointer.y === 400);
    await p.keyboard.type("Hi ");
    // An app shortcut belongs to the remote computer now.
    await p.keyboard.press("Control+K");
    for (let i = 0; i < 3; i++) await p.mouse.wheel(0, 120);
    await p.waitForFunction(() => globalThis.__mock.desktop.state().text === "Hi " && globalThis.__mock.desktop.state().scroll === 3);
    assert.equal(await p.getByRole("dialog").count(), 0);
    // A drag that leaves the screen goes on, and nothing stays pressed.
    await p.mouse.down();
    await p.mouse.move(5, 5, { steps: 4 });
    await p.waitForFunction(() => globalThis.__mock.desktop.state().pointer.buttons === 1 && globalThis.__mock.desktop.state().pointer.x === 0);
    await p.mouse.up();
    await p.waitForFunction(() => globalThis.__mock.desktop.state().pointer.buttons === 0);
    await shot(p, "desktop");
    await p.keyboard.press("Control+Alt+Enter");
    await p.waitForFunction(() => document.activeElement?.getAttribute("role") === "toolbar" && !globalThis.__mock.desktop.state().held.length);
    await p.keyboard.press("Control+K");
    await p.getByRole("dialog").waitFor();
    await p.keyboard.press("Escape");
    await p.getByRole("button", { name: "Send Ctrl+Alt+Del" }).click();
    await p.waitForFunction(() => globalThis.__mock.args("desktop_input").some((a) => a.events.some((e) => e.code === "Delete" && !e.down)));
  },
  async "desktop: a hidden tab stops the frames, and they come back by themselves"(p) {
    await desktop(p, "monitoring desktop");
    const state = () => p.evaluate(() => globalThis.__mock.desktop.state());
    await rail(p, "Deck");
    await p.waitForTimeout(300);
    const { frames, unacked } = await state();
    assert.equal(unacked, 2);
    await p.waitForTimeout(400);
    assert.equal((await state()).frames, frames);
    await p.getByRole("tab", { name: /monitoring desktop/ }).click();
    await p.waitForFunction((n) => globalThis.__mock.desktop.state().frames > n + 5, frames);
  },
  async "desktop: the clipboard goes both ways, and not with the vault locked"(p) {
    await desktop(p, "office-pc");
    const state = () => p.evaluate(() => globalThis.__mock.desktop.state());
    await p.evaluate(() => globalThis.__TAURI_INTERNALS__.invoke("plugin:clipboard-manager|write_text", { text: "from here" }));
    await p.keyboard.press("Control+V");
    await p.waitForFunction(() => globalThis.__mock.desktop.state().text === "from here");
    await p.evaluate(() => globalThis.__mock.desktop.copy("from there"));
    await p.waitForFunction(() => globalThis.__mock.args("plugin:clipboard-manager|write_text").at(-1).text === "from there");
    // What came from there does not go back.
    await p.keyboard.press("Control+V");
    await p.waitForTimeout(200);
    assert.equal((await args(p, "desktop_clipboard")).length, 1);
    await p.keyboard.down("Shift");
    await p.waitForFunction(() => globalThis.__mock.desktop.state().held.includes("ShiftLeft"));
    await p.evaluate(() => globalThis.__mock.emit("vault:changed", { state: "locked", keychainAvailable: true, keychainEnabled: false }));
    await p.locator("input[type=password]").waitFor();
    await p.waitForFunction(() => !globalThis.__mock.desktop.state().held.length);
    const sent = (await args(p, "desktop_input")).length;
    await p.keyboard.up("Shift");
    await p.locator("input[type=password]").pressSequentially("right");
    assert.equal((await args(p, "desktop_input")).length, sent);
    assert.equal((await state()).text.includes("right"), false);
    await p.keyboard.press("Enter");
    await p.locator("[data-desktop=open]").waitFor();
    assert.equal((await args(p, "desktop_close")).length, 0);
    assert.equal((await args(p, "desktop_open")).length, 1);
  },
  async "desktop: scale, resolution of the pane and full screen"(p) {
    await desktop(p, "office-pc");
    const scale = async (name) => {
      await p.getByRole("button", { name: "Screen size" }).click();
      await p.getByRole("menuitem", { name }).click();
    };
    // RDP opens with the size of the pane.
    const [first] = await args(p, "desktop_open");
    const box = await p.locator("[data-desktop=open] canvas").boundingBox();
    assert.ok(Math.abs(first.width - box.width) <= 2 && Math.abs(first.height - box.height) <= 2, `${first.width}x${first.height}`);
    await scale("Use the resolution of the pane");
    await p.getByRole("button", { name: "Full screen" }).click();
    await until(p, "desktop_resize");
    await p.waitForFunction(() => globalThis.__mock.desktop.state().width === innerWidth && globalThis.__mock.desktop.state().height === innerHeight);
    await p.waitForTimeout(2800);
    await shot(p, "desktop-full");
    // Out of reach until the mouse gets to the top.
    await p.mouse.move(680, 2);
    await p.getByRole("button", { name: "Leave full screen" }).click();
    assert.deepEqual((await args(p, "plugin:window|set_fullscreen")).map((a) => a.value), [true, false]);
    await scale("Real size");
    await p.waitForTimeout(200);
    const { drawn, remote } = await p.locator("[data-desktop=open] canvas").evaluate((el) => ({ drawn: el.getBoundingClientRect().width, remote: el.width }));
    assert.equal(drawn, remote);
  },
  async "desktop: cancel, failure, end and reconnect"(p) {
    await p.evaluate(() => globalThis.__mock.desktop.next("slow"));
    await desktop(p, "monitoring desktop", "opening");
    await p.getByRole("button", { name: "Cancel", exact: true }).click();
    const [{ opId }] = await args(p, "desktop_open");
    assert.ok((await args(p, "op_cancel")).some((a) => a.opId === opId));
    await p.evaluate(() => globalThis.__mock.desktop.next("refused"));
    await p.getByRole("button", { name: "Connect", exact: true }).click();
    await p.getByRole("alert").getByText("connection refused").waitFor();
    await shot(p, "desktop-failed");
    await p.evaluate(() => globalThis.__mock.desktop.next("insecure"));
    await p.getByRole("button", { name: "Try again" }).click();
    await p.getByText("This connection is not encrypted").waitFor();
    await p.evaluate(() => globalThis.__mock.desktop.end());
    await p.getByText("The remote computer ended the session").waitFor();
    await p.locator("[data-desktop=ended]").getByRole("button", { name: "Reconnect" }).click();
    await p.locator("[data-desktop=open]").waitFor();
    const closed = (await args(p, "desktop_close")).length;
    await closeTab(p, "monitoring desktop");
    await until(p, "desktop_close", closed + 1);
  },
  async "git: from the inbox, a conversation is answered and resolved, and a pull is approved and merged"(p) {
    const actions = async (n) => (await until(p, "forge_act", n)).map((a) => a.action);
    const button = (name) => p.getByRole("button", { name, exact: true });
    await rail(p, /^Git/);
    await p.getByRole("button", { name: /Cache the product search/ }).click();
    await p.getByRole("textbox", { name: "Write a reply" }).fill("It does now");
    await button("Reply").click();
    await p.getByText("It does now", { exact: true }).waitFor();
    await button("Resolve").click();
    await button("Reopen conversation").or(p.getByRole("button", { name: /search\/cache\.ts:42.*Resolved/ })).first().waitFor();
    await button("Approve").click();
    await p.getByText("Ready to merge", { exact: true }).waitFor();
    await button("Merge").click();
    const dialog = p.getByRole("dialog");
    await dialog.getByText("platform/storefront").waitFor();
    await shot(p, "git-merge");
    assert.equal((await actions(3)).length, 3, "merged before the confirmation");
    await dialog.getByRole("button", { name: "Merge now" }).click();
    const sent = await actions(4);
    const headSha = "418".repeat(10);
    assert.deepEqual(sent.map((a) => a.type), ["reply", "resolve", "approve", "merge"]);
    assert.equal(sent[2].headSha, headSha);
    assert.deepEqual(sent[3], { type: "merge", headSha, squash: false, removeBranch: true, whenReady: false });
    await p.getByText(/^Merged ·/).waitFor();
  },
  async "git: a comment on a line of the changes stays under it"(p) {
    await rail(p, /^Git/);
    await p.getByRole("button", { name: /Split the checkout form/ }).click();
    await p.getByText(/^Changes/).click();
    await p.getByText("0 of 3 viewed").waitFor();
    // The box opens with the focus.
    await p.getByRole("button", { name: "Comment on line 41" }).click();
    await p.keyboard.type("What if the clock changes?");
    await shot(p, "git-diff");
    await p.setViewportSize({ width: 800, height: 600 });
    await shot(p, "git-diff-small");
    await p.keyboard.press("Control+Enter");
    const [{ action }] = await until(p, "forge_act");
    assert.deepEqual([action.type, action.oldLine, action.newLine, action.headSha], ["commentLine", null, 41, "409".repeat(10)]);
    await p.locator('[data-line="+41"]').getByText("What if the clock changes?").waitFor();
    assert.equal(await p.getByRole("textbox", { name: "Comment on line 41" }).count(), 0);
  },
  async "git: a token about to end is renewed until a chosen day"(p) {
    await rail(p, /^Git/);
    await p.getByRole("button", { name: "Renew", exact: true }).click();
    const dialog = p.getByRole("dialog");
    await dialog.getByLabel("Valid until").fill("2099-01-31");
    await shot(p, "git-renew");
    await dialog.getByRole("button", { name: "Renew token" }).click();
    const [sent] = await until(p, "forge_renew_token");
    assert.deepEqual([sent.accountId, sent.expiresOn], ["forge-1", "2099-01-31"]);
    await p.getByText("Token renewed").first().waitFor();
  },
  async "git: a new account explains how to get the token of each service"(p) {
    await rail(p, /^Git/);
    await p.getByRole("button", { name: "Add account", exact: true }).first().click();
    const dialog = p.getByRole("dialog");
    await dialog.getByRole("combobox", { name: "Service" }).click();
    await p.getByRole("option", { name: "Gitea / Forgejo" }).click();
    const page = dialog.getByRole("button", { name: "Open token page" });
    assert.ok(await page.isDisabled());
    await dialog.getByLabel("Address").fill("https://git.example.com");
    assert.ok(await page.isEnabled());
    await dialog.getByText(/Read and write in repository and issue/).waitFor();
    await shot(p, "git-account-gitea");
  },
  async "git: in a project, a branch becomes a pull request and an issue is closed"(p) {
    const button = (name) => p.getByRole("button", { name, exact: true });
    await rail(p, /^Git/);
    await p.getByRole("tab", { name: "Projects", exact: true }).click();
    await p.getByRole("button", { name: /platform\/storefront/ }).click();
    await p.getByRole("tab", { name: "Branches", exact: true }).click();
    await shot(p, "git-project");
    await button("New pull request from feature/88-gift-cards").click();
    const dialog = p.getByRole("dialog");
    await dialog.getByRole("button", { name: "Into the branch: main" }).waitFor();
    await dialog.getByRole("button", { name: /^Reviewers:/ }).click();
    await p.getByRole("option", { name: "Carlos Menezes" }).click();
    await p.keyboard.press("Escape");
    await shot(p, "git-new-pull");
    await dialog.getByRole("button", { name: "Create pull request" }).click();
    const [{ pull }] = await until(p, "forge_create_pull");
    assert.deepEqual([pull.sourceBranch, pull.targetBranch, pull.title, pull.reviewers], ["feature/88-gift-cards", "main", "Gift cards", ["2"]]);
    await p.getByRole("heading", { name: /^Gift cards/ }).waitFor();
    await rail(p, /^Git/);
    await p.getByRole("tab", { name: /^Inbox/ }).click();
    await p.getByRole("button", { name: /Search is slow on mobile/ }).click();
    await p.getByText("four seconds").waitFor();
    await shot(p, "git-issue");
    await button("Close issue").click();
    await button("Reopen issue").waitFor();
    const [{ action }] = await until(p, "forge_act_on_issue");
    assert.deepEqual(action, { type: "setOpen", open: false });
  },
  async "boards: a card moves through the workflow, one stops for a field and a new one is created"(p) {
    await rail(p, /^Boards/);
    await p.getByRole("button", { name: /^Shop team/ }).click();
    const tile = (key) => p.locator(`[data-card="${key}"]`);
    const column = (name) => p.getByRole("region", { name, exact: true });
    await tile("SHOP-38").focus();
    await p.keyboard.press("Alt+ArrowRight");
    await until(p, "board_move");
    await column("Test").locator('[data-card="SHOP-38"]').waitFor();
    await p.getByText("In progress → Review → Test").waitFor();
    // The last column is still within reach with the card open.
    await tile("SHOP-35").click();
    const panel = p.getByRole("region", { name: "SHOP-35" });
    await panel.waitFor();
    const last = column("Done");
    await last.scrollIntoViewIfNeeded();
    const [from, to, side] = [await tile("SHOP-35").boundingBox(), await last.boundingBox(), await panel.boundingBox()];
    assert.ok(to.x + to.width <= side.x + 1, "the panel covers the last column");
    await p.mouse.move(from.x + 20, from.y + 10);
    await p.mouse.down();
    await p.mouse.move(to.x + 60, to.y + 120, { steps: 6 });
    await p.mouse.up();
    const dialog = p.getByRole("dialog");
    await dialog.getByText("To go through Done, the tool asks for:").waitFor();
    await shot(p, "board-stop");
    await dialog.getByRole("combobox").click();
    await p.getByRole("option", { name: "Fixed" }).click();
    await dialog.getByRole("button", { name: "Continue" }).click();
    await last.locator('[data-card="SHOP-35"]').waitFor();
    await p.getByRole("button", { name: "Close card" }).click();
    await p.getByRole("button", { name: "New card in Test" }).click();
    await dialog.getByLabel("Title").fill("Try the gift message");
    await dialog.getByRole("button", { name: "Create card" }).click();
    const [{ card }] = await until(p, "board_card_create");
    assert.equal(card.sprintId, "s10");
    await column("Test").getByText("Try the gift message").waitFor();
  },
  async "boards: a card is dragged to another lane"(p) {
    await rail(p, /^Boards/);
    await p.getByRole("button", { name: /^Stock/ }).click();
    const lane = (id) => p.locator(`[data-column="Work"] [data-lane="${id}"]`);
    const tile = p.locator('[data-card="202"]');
    await lane("ln0").locator('[data-card="202"]').waitFor();
    const [from, to] = [await tile.boundingBox(), await lane("ln1").boundingBox()];
    await p.mouse.move(from.x + 20, from.y + 10);
    await p.mouse.down();
    await p.mouse.move(to.x + 60, to.y + to.height / 2, { steps: 6 });
    await p.mouse.up();
    const [{ request }] = await until(p, "board_move");
    assert.equal(request.cardId, "202");
    assert.deepEqual([request.target.columnId, request.target.laneId], ["Work", "ln1"]);
    await lane("ln1").locator('[data-card="202"]').waitFor();
  },
  async "boards: a card opens in its own tab, from my cards and from the search"(p) {
    await rail(p, /^Boards/);
    await p.getByText("My cards", { exact: true }).click();
    await p.getByText("Move the order history to the new API").first().click();
    await p.getByRole("button", { name: "Flag as impediment" }).waitFor();
    await p.keyboard.press("Control+K");
    await p.keyboard.type("SHOP-41");
    await p.getByRole("option", { name: /SHOP-41 · / }).click();
    await p.getByRole("button", { name: "Start a branch" }).waitFor();
  },
  async "observe: from the name of an application to its error, trace and logs"(p) {
    await p.keyboard.press("Control+K");
    await p.keyboard.type("middleware-core");
    await p.getByRole("option", { name: /middleware-core.*New Relic/ }).first().click();
    await p.locator("canvas").first().waitFor();
    await p.getByText("PaymentGatewayTimeout").first().click();
    await p.getByText("PaymentGateway.charge").first().waitFor();
    await p.getByRole("button", { name: "See trace" }).click();
    await p.getByRole("button", { name: "Logs of this trace" }).waitFor();
    await p.getByRole("button", { name: "Logs of this trace" }).click();
    await p.getByText(/with this trace id/).first().waitFor();
    // Leaving the logs returns to the trace.
    await p.getByRole("button", { name: "Back" }).click();
    await p.getByRole("button", { name: "Logs of this trace" }).waitFor();
  },
  async "observe: a source that fails leaves the others, and widgets move with the keyboard"(p) {
    await rail(p, "Dashboards");
    await p.getByText("Shop production").first().click();
    await p.locator("canvas").nth(1).waitFor();
    await p.getByRole("article", { name: "Cloud Run instances" }).getByRole("button", { name: "Try again" }).waitFor();
    await p.getByRole("article", { name: "Orders today" }).getByText("3,182").waitFor();
    await p.getByRole("button", { name: "Arrange" }).click();
    const before = (await args(p, "entity_save")).length;
    await p.getByRole("button", { name: "Resize Orders today" }).press("ArrowDown");
    const saved = (await until(p, "entity_save", before + 1)).slice(before).filter((s) => s.kind === "widget");
    assert.ok(saved.some((s) => s.value.title === "Orders today" && s.value.place.h === 3));
  },
  async "agents: allow items, ask about production and start"(p) {
    await rail(p, "AI agents");
    await p.getByText("Nothing is allowed yet").waitFor();
    const access = (name) => p.getByRole("radiogroup", { name: `Access to ${name}` });
    await access("gitea").getByRole("radio", { name: "Write" }).click();
    let saved = (await until(p, "mcp_config_set")).at(-1).value;
    assert.equal(Object.values(saved.grants.hosts)[0], "write");
    // Production asks first, and giving up changes nothing.
    await access("web-01").getByRole("radio", { name: "Write" }).click();
    await p.getByRole("dialog").getByText("web-01").waitFor();
    await p.getByRole("dialog").getByRole("button", { name: "Cancel" }).click();
    assert.equal((await args(p, "mcp_config_set")).length, 1);
    await access("web-01").getByRole("radio", { name: "Read" }).click();
    saved = (await until(p, "mcp_config_set", 2)).at(-1).value;
    assert.deepEqual(Object.values(saved.grants.hosts).sort(), ["read", "write"]);
    await p.getByRole("tab", { name: /^Keys/ }).click();
    assert.equal(await p.getByRole("radio", { name: "Write" }).count(), 0);
    await p.getByRole("button", { name: "Start", exact: true }).click();
    await p.getByText("On, at 127.0.0.1:47613").waitFor();
    await p.getByRole("button", { name: "Stop", exact: true }).click();
    await p.getByText("Off", { exact: true }).waitFor();
  },
  async "agents: a change waits for the answer and stays in the log"(p) {
    await p.goto(`${BASE}?agents`);
    await rail(p, "AI agents");
    await p.getByText("SELECT id, status, total").waitFor();
    await p.evaluate(() => {
      globalThis.__mock.mcp.ask({});
      globalThis.__mock.mcp.ask({ tool: "delete_file", action: "delete", detail: "/var/www/old", destructive: true });
    });
    const dialog = p.getByRole("dialog");
    await dialog.getByText("systemctl restart php8.3-fpm").waitFor();
    await dialog.getByText("1 more waiting").waitFor();
    // Neither Esc nor Enter allows anything by accident.
    await p.keyboard.press("Escape");
    assert.equal((await args(p, "mcp_answer")).length, 0);
    await shot(p, "agents-request");
    await dialog.getByRole("button", { name: "Allow", exact: true }).click();
    await dialog.getByText("/var/www/old").waitFor();
    assert.equal(await dialog.getByRole("button", { name: /Always allow/ }).count(), 0);
    assert.equal(await p.evaluate(() => document.activeElement.textContent.trim()), "Don't allow");
    await p.keyboard.press("Enter");
    await dialog.waitFor({ state: "detached" });
    assert.deepEqual((await args(p, "mcp_answer")).map((a) => a.answer), ["allow", "deny"]);
    await p.getByLabel("Filter the activity").fill("var/www/old");
    const row = p.locator("[data-test=agent-log] li");
    await row.getByText("Not allowed").waitFor();
    await row.getByRole("button").click();
    await row.getByText("delete_file").waitFor();
  },
  async "agents: install in each program, with the token only when asked"(p) {
    await rail(p, "AI agents");
    await p.getByRole("tab", { name: "Install" }).click();
    await p.getByText('claude mcp add --scope user --transport stdio hostdeck -- "C:\\Program Files\\Hostdeck\\hostdeck.exe" --mcp').waitFor();
    for (const name of ["Claude", "ChatGPT / Codex", "ChatGPT in the browser", "Cursor", "Antigravity", "OpenCode", "VS Code (Copilot)", "Another program"]) {
      await p.getByRole("button", { name, exact: true }).click();
      await p.getByRole("heading", { name, exact: true }).waitFor();
    }
    assert.equal((await args(p, "mcp_token")).length, 0);
    await p.getByRole("button", { name: "Show the token" }).click();
    await p.getByText(/^Bearer /).waitFor();
    await p.getByRole("tab", { name: "Options" }).click();
    await p.getByLabel("Port", { exact: true }).fill("80");
    await p.getByText("Use a port from 1024 to 65535.").waitFor();
    await p.getByRole("button", { name: "Choose folder" }).click();
    assert.equal((await until(p, "mcp_config_set")).at(-1).value.localFolder, "C:\\Users\\alex\\Sync");
  },
  async "containers: filter, stop, start and what fails"(p) {
    await containers(p);
    await p.getByPlaceholder("Search containers").fill("redis");
    await p.waitForFunction(() => document.querySelectorAll("[data-container]").length === 1);
    await p.getByPlaceholder("Search containers").fill("");
    await p.getByRole("button", { name: "Running only" }).click();
    await row(p, "shop-migrate-1").waitFor({ state: "detached" });
    await p.getByRole("button", { name: "Running only" }).click();
    await p.getByRole("button", { name: "Stop shop-cache-1" }).click();
    await row(p, "shop-cache-1").getByText("Stopping").waitFor();
    await p.getByRole("button", { name: "Start shop-cache-1", exact: true }).click();
    await p.getByRole("button", { name: "Stop shop-cache-1" }).waitFor();
    // Nothing to confirm on this computer.
    assert.ok((await args(p, "container_action")).every((a) => a.confirmed === false));
    await p.getByRole("button", { name: "Start old-registry", exact: true }).click();
    await p.getByRole("alert").getByText("port is already allocated").waitFor();
    // Restarting a project leaves alone what had already ended.
    await p.getByRole("button", { name: "Restart shop", exact: true }).click();
    const last = (await until(p, "container_action", 4)).at(-1);
    assert.equal(last.ids.length, 5);
    await p.getByRole("button", { name: "Open http://localhost:8080" }).click();
    assert.equal((await until(p, "plugin:opener|open_url"))[0].url, "http://localhost:8080");
  },
  async "containers: a new reading keeps the menu, the focus and the rows"(p) {
    await p.goto(`${BASE}?containers=many`);
    await containers(p);
    await row(p, "project-1-service-6-1").evaluate((el) => (el.dataset.same = "1"));
    const cpu = row(p, "project-1-service-6-1").locator('[data-cell="cpu"]');
    const before = await cpu.innerText();
    await p.getByRole("button", { name: "Show project-1-service-6-1" }).focus();
    await p.keyboard.press("Shift+F10");
    await p.getByRole("menuitem", { name: "Restart" }).hover();
    await p.waitForFunction((b) => document.querySelector('[data-same="1"] [data-cell="cpu"]').textContent !== b, before);
    assert.equal(await p.getByRole("menuitem", { name: "Restart" }).getAttribute("data-highlighted"), "");
    await p.keyboard.press("Escape");
    await p.waitForTimeout(100);
    assert.equal(await p.evaluate(() => document.activeElement.getAttribute("aria-label")), "Show project-1-service-6-1");
    await p.keyboard.press("ArrowDown");
    assert.equal(await p.evaluate(() => document.activeElement.getAttribute("aria-label")), "Show project-1-service-7-1");
  },
  async "containers: logs follow, pause, find and survive a restart"(p) {
    await containers(p);
    await p.getByRole("button", { name: "Show shop-api-1" }).click();
    const log = p.getByRole("log");
    await log.getByText("POST /orders").first().waitFor();
    const atEnd = (when) => p.waitForFunction(() => {
      const el = document.querySelector("[role=log]");
      return el.scrollHeight - el.scrollTop - el.clientHeight < 4;
    }, undefined, { timeout: 2000 }).catch(() => assert.fail(`${when}: not at the end`));
    await atEnd("on opening");
    await log.hover();
    await p.mouse.wheel(0, -600);
    const button = p.getByRole("button", { name: /new lines?$/ });
    await button.waitFor();
    const top = await log.evaluate((el) => el.scrollTop);
    await p.waitForTimeout(900);
    assert.equal(await log.evaluate((el) => el.scrollTop), top);
    await button.click();
    await atEnd("following again");
    await p.getByPlaceholder("Search the logs").fill("gateway");
    await p.keyboard.press("Enter");
    await log.locator("mark").first().waitFor();
    await p.getByPlaceholder("Search the logs").fill("");
    await p.getByRole("button", { name: "Follow" }).click();
    await p.getByRole("button", { name: "Stop shop-api-1" }).click();
    await p.getByText("The container is not running.").waitFor();
    await p.getByRole("button", { name: "Start shop-api-1", exact: true }).click();
    await log.getByText("api: started").waitFor();
    assert.equal(await log.getByText("api: shutting down").count(), 1);
    assert.equal(await log.getByText("may be missing").count(), 0);
    // Far more than what stays: the oldest go, and the end is still what is seen.
    await p.evaluate(() => globalThis.__mock.containers.flood("shop-api-1", 30_000));
    await log.getByText("flood 29999").waitFor();
    await atEnd("after many lines");
    assert.ok((await p.locator("[data-line]").count()) <= 10_200);
    await p.keyboard.press("Escape");
  },
  async "containers: values of the environment are asked for one by one and forgotten"(p) {
    await containers(p);
    await p.getByRole("button", { name: "Show shop-api-1" }).click();
    await p.getByRole("tab", { name: "Environment" }).click();
    await p.getByText("PAYMENT_TOKEN").waitFor();
    assert.equal((await args(p, "container_env")).length, 0);
    await p.getByRole("button", { name: "Show the value of PAYMENT_TOKEN" }).click();
    await p.getByText("example-token").waitFor();
    const watches = (await args(p, "container_watch")).length;
    await p.getByRole("button", { name: "Lock vault" }).click();
    await p.locator("input[type=password]").waitFor();
    assert.equal(await p.getByText("example-token").count(), 0);
    assert.equal(await p.locator("[data-container]").count(), 0);
    const { opId } = (await args(p, "container_watch")).at(-1);
    assert.ok((await args(p, "op_cancel")).some((a) => a.opId === opId), "the watch was not cancelled");
    assert.equal((await args(p, "container_watch")).length, watches);
  },
  async "containers: cleaning removes only what was shown and checked"(p) {
    await containers(p);
    await p.getByRole("tab", { name: "Images" }).click();
    await p.getByRole("button", { name: "Clean unused" }).click();
    const dialog = p.getByRole("dialog");
    await dialog.getByText("4 selected, 1.4 GB").waitFor();
    await dialog.getByRole("checkbox", { name: "node:22-slim" }).click();
    await dialog.getByRole("button", { name: "Remove 3" }).click();
    const [{ kind, ids }] = await until(p, "container_resource_remove");
    assert.deepEqual([kind, ids.length], ["image", 3]);
    await p.getByText("shop/api:2.13.2").waitFor({ state: "detached" });
    await p.getByText("node:22-slim").waitFor();
    // Volumes start unchecked, and the networks of the engine cannot be chosen.
    await p.getByRole("tab", { name: "Volumes" }).click();
    await p.getByRole("button", { name: "Clean unused" }).click();
    assert.ok(await dialog.getByRole("button", { name: "Remove 0" }).isDisabled());
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await p.getByRole("tab", { name: "Networks", exact: true }).click();
    assert.ok(await p.getByRole("checkbox", { name: "Select host" }).isDisabled());
  },
  async "containers: production asks, and what is off waits for the user"(p) {
    await containers(p);
    await engine(p, /Ubuntu/);
    await p.getByText("Ubuntu-24.04 is off").waitFor();
    await p.waitForTimeout(300);
    assert.ok((await args(p, "container_watch")).every((a) => a.source.place.type === "local"));
    await p.getByRole("button", { name: "Turn on Ubuntu-24.04" }).click();
    await row(p, "sandbox-app-1").waitFor();
    await engine(p, /web-01/);
    await row(p, "storefront-app-1").waitFor();
    await p.getByRole("note", { name: "Production" }).first().waitFor();
    await p.getByRole("button", { name: "Stop storefront-app-1" }).click();
    await p.getByRole("dialog").getByRole("button", { name: "Cancel" }).click();
    assert.equal((await args(p, "container_action")).length, 0);
    await p.getByRole("button", { name: "Stop storefront-app-1" }).click();
    await p.getByRole("dialog").getByRole("button", { name: "Stop" }).click();
    assert.equal((await until(p, "container_action"))[0].confirmed, true);
    await p.getByRole("button", { name: "Terminal: storefront-proxy-1" }).click();
    const [{ source }] = await until(p, "terminal_open");
    assert.deepEqual([source.type, source.source.place.hostId], ["container", "h-web1"]);
    // A file of this computer does not exist in there, and must not be sent to the host.
    await p.waitForTimeout(400);
    await p.evaluate(() => globalThis.__mock.copyFiles(["C:\\x\\photo.png"]));
    await p.keyboard.press("Control+Shift+V");
    await p.getByText("Files can't be pasted into a container").waitFor();
    assert.equal((await args(p, "terminal_send_files")).length, 0);
  },
  async "containers: a dropped connection comes back by itself"(p) {
    await containers(p);
    await p.evaluate(() => globalThis.__mock.containers.drop("local"));
    await p.getByText("Connection lost.").waitFor();
    await p.getByText("Connection lost.").waitFor({ state: "detached" });
    // Leaving the page stops following it.
    await p.getByRole("tab", { name: "Deck" }).click();
    const { opId } = (await args(p, "container_watch")).at(-1);
    await p.waitForFunction((id) => globalThis.__mock.args("op_cancel").some((a) => a.opId === id), opId);
  },
  async "containers: without an engine nothing leads there, and an open page stays"(p) {
    const icon = p.getByRole("navigation").first().getByRole("button", { name: "Containers" });
    await icon.waitFor();
    await p.locator("article", { hasText: "web-01" }).first().click({ button: "right" });
    await p.getByRole("menuitem", { name: "Containers" }).click();
    await row(p, "storefront-app-1").waitFor();
    await p.evaluate(() => globalThis.__mock.containers.none());
    await icon.waitFor({ state: "detached" });
    await p.getByText("is no longer there").waitFor();
    await p.goto(`${BASE}?containers=none`);
    await p.locator("article").first().waitFor();
    await until(p, "container_engines", 2);
    assert.equal(await icon.count(), 0);
    await p.keyboard.press("Control+K");
    await p.getByRole("dialog").locator("input").fill("Containers");
    await p.waitForTimeout(300);
    assert.equal(await p.getByRole("option", { name: "Go to Containers" }).count(), 0);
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
