/**
 * Walks through the UI in the simulator and saves the screenshots in docs/screenshots/.
 * Usage: `pnpm dev:mock` in one terminal and `pnpm shots [filter]` in another.
 */
import { mkdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const BASE = process.env.MOCK_URL ?? "http://127.0.0.1:1421/";
const OUT = process.env.SHOTS_DIR ?? fileURLToPath(new URL("../docs/screenshots/", import.meta.url));
const only = process.argv[2];
mkdirSync(OUT, { recursive: true });

const rail = (p, name) => p.getByRole("navigation").first().getByRole("button", { name }).click();
const cardAction = (p, host, name) => p.locator("article", { hasText: host }).first().getByRole("button", { name }).first().click();
const terminal = async (p) => {
  await cardAction(p, "web-01", /terminal/i);
  await p.locator(".xterm-helper-textarea").first().waitFor({ state: "attached" });
  await p.waitForTimeout(700);
  await p.keyboard.type("systemctl status nginx\r");
};
const files = async (p) => {
  await cardAction(p, "web-01", /files/i);
  await p.getByText("artisan").first().waitFor();
};
const database = async (p, sql = "SELECT * FROM public.orders;") => {
  await cardAction(p, "db-primary", /database/i);
  await p.locator(".cm-content").first().waitFor();
  await p.locator(".cm-content").first().click();
  await p.keyboard.type(sql);
  await p.keyboard.press("Escape");
  await p.keyboard.press("Control+Enter");
  await p.locator("canvas").first().waitFor();
};

const notebook = async (p) => {
  await rail(p, "Notes");
  await p.getByRole("treeitem", { name: "Welcome", exact: true }).waitFor();
};
const note = async (p, name) => {
  await notebook(p);
  await p.keyboard.press("Control+Shift+O");
  const dialog = p.getByRole("dialog");
  await dialog.locator("input").first().fill(name);
  await dialog.getByRole("option", { name }).first().waitFor();
  await p.keyboard.press("Enter");
  await dialog.waitFor({ state: "detached" });
  await p.waitForTimeout(600);
};

const openDb = async (p, name) => {
  await p.locator("aside").getByText(name, { exact: true }).dblclick();
  await p.locator(".cm-content").first().waitFor();
  await p.getByRole("treeitem").first().waitFor();
};
const openNode = async (p, ...names) => {
  for (const name of names) {
    await p.getByRole("treeitem", { name }).first().click();
    await p.keyboard.press("ArrowRight");
    await p.waitForTimeout(250);
  }
};

/** Opens a request by name in the palette. */
const request = async (p, name) => {
  await p.locator("aside").getByText("Shop API", { exact: true }).waitFor();
  await p.keyboard.press("Control+K");
  const dialog = p.getByRole("dialog");
  await dialog.locator("input").first().fill(name);
  await dialog.getByRole("option", { name }).first().waitFor();
  await p.waitForTimeout(400);
  await dialog.getByRole("option", { name }).first().click();
  await dialog.waitFor({ state: "detached" });
  await p.waitForTimeout(700);
};
const dashboard = async (p) => {
  await rail(p, "Dashboards");
  await p.getByText("Shop production").first().click();
  await p.locator("canvas").nth(1).waitFor();
  await p.getByRole("article", { name: "Orders today" }).getByText("3,182").waitFor();
};
const send = async (p) => {
  await p.getByRole("button", { name: /^(Send|Enviar)$/ }).click();
  await p.waitForTimeout(900);
};

/** [name, theme, width, height, query, steps] */
const scenes = [
  ["vault-create", "light", 1280, 800, "state=missing"],
  ["vault-kit", "dark", 1280, 800, "state=missing", async (p) => {
    const pw = p.locator("input[type=password]");
    await pw.nth(0).fill("a rather long password 2026");
    await pw.nth(1).fill("a rather long password 2026");
    await p.locator("form button[type=submit]").click();
    await p.locator("[data-test=kit]").waitFor();
  }],
  ["vault-locked", "dark", 1280, 800, "state=locked"],
  ["deck-dark", "dark", 1440, 900, ""],
  ["deck-light", "light", 1440, 900, ""],
  ...["claude", "github-dark", "dracula", "ayu-dark"].flatMap((v) => [[`theme-${v}-deck`, v, 1280, 800, ""], [`theme-${v}-terminal`, v, 1280, 800, "", terminal]]),
  ["deck-narrow", "dark", 860, 640, ""],
  ["deck-empty", "light", 1280, 800, "empty"],
  ["deck-pt", "light", 1280, 800, "locale=pt-BR"],
  ["terminal-split", "dark", 1440, 900, "", async (p) => {
    await terminal(p);
    await p.keyboard.press("Control+Shift+D");
    await p.waitForTimeout(900);
    await p.keyboard.type("ls\r");
  }],
  ...[["snippets", "Snippets"], ["history", "History"], ["themes", "Themes"]].map(([name, tab]) => [`terminal-${name}`, "dark", 1280, 800, "", async (p) => {
    await terminal(p);
    await p.keyboard.press("Control+Shift+S");
    await p.getByRole("tab", { name: tab }).click();
    if (name === "themes") await p.getByRole("radio", { name: "Kanagawa Wave" }).click();
  }]),
  ["terminal-light", "light", 1280, 800, "", terminal],
  ...[["terminal-blocks", "dark", ""], ["terminal-blocks-pt", "light", "locale=pt-BR"]].map(([name, theme, extra]) => [name, theme, 1280, 800, extra, async (p) => {
    await p.keyboard.press("Control+Shift+T");
    await p.locator(".xterm-helper-textarea").first().waitFor({ state: "attached" });
    await p.waitForTimeout(700);
    await p.keyboard.type("ls\r");
    await p.waitForTimeout(200);
    await p.keyboard.type("fail\r");
    await p.waitForTimeout(200);
    await p.keyboard.press("Control+Shift+K");
    await p.locator("[data-test=terminal-input] .cm-content").click();
    await p.keyboard.type("git che");
    await p.keyboard.press("Tab");
    await p.waitForTimeout(300);
    await p.keyboard.press("Alt+ArrowUp");
  }]),
  ["terminal-profiles", "light", 1280, 800, "", (p) => rail(p, "Terminal")],
  ["files-dark", "dark", 1440, 900, "transfers", files],
  ["files-light", "light", 1280, 800, "transfers", files],
  ["files-narrow", "dark", 900, 640, "", files],
  ["database-dark", "dark", 1440, 900, "", database],
  ["database-light", "light", 1440, 900, "", database],
  ["database-error", "dark", 1280, 800, "", async (p) => {
    await database(p);
    await p.locator(".cm-content").first().click();
    await p.keyboard.press("Control+A");
    await p.keyboard.type("SELECT * FROM broken;");
    await p.keyboard.press("Control+Enter");
  }],
  ["notes-dark", "dark", 1440, 900, "", (p) => note(p, "Database primary")],
  ["notes-light", "light", 1440, 900, "", (p) => note(p, "Web servers")],
  ["notes-reading", "light", 1280, 900, "", async (p) => {
    await note(p, "Markdown examples");
    await p.locator(".cm-content").first().waitFor();
    await p.keyboard.press("Control+Shift+R");
  }],
  ["notes-large", "dark", 1440, 900, "", async (p) => {
    await note(p, "Markdown examples");
    await p.locator(".cm-content").first().click();
    for (let i = 0; i < 6; i++) await p.keyboard.press("Control+=");
  }],
  ["notes-canvas", "dark", 1440, 900, "", (p) => note(p, "Infrastructure map")],
  ["notes-graph", "dark", 1280, 800, "", async (p) => {
    await notebook(p);
    await p.keyboard.press("Control+Alt+G");
    await p.waitForTimeout(1500);
  }],
  ["notes-base", "light", 1280, 800, "", async (p) => {
    await notebook(p);
    await p.getByRole("treeitem", { name: "Runbooks", exact: true }).last().click();
  }],
  ["notes-search", "dark", 1280, 800, "", async (p) => {
    await notebook(p);
    await p.keyboard.press("Control+Shift+P");
    await p.getByRole("textbox", { name: "Search in the notes" }).fill("tag:runbook nginx");
  }],
  ["notes-pt", "light", 1280, 800, "locale=pt-BR", async (p) => {
    await rail(p, "Notas");
    await p.getByRole("treeitem", { name: "Welcome", exact: true }).click();
  }],
  ["notes-empty", "light", 1280, 800, "empty", (p) => rail(p, "Notes")],
  ["notes-import", "light", 1280, 900, "", async (p) => {
    await notebook(p);
    await p.getByRole("button", { name: "Notebook: Infrastructure" }).click();
    await p.getByRole("menuitem", { name: "Import", exact: true }).click();
    await p.getByRole("dialog").getByRole("button", { name: /^Obsidian/ }).click();
    await p.getByRole("dialog").getByLabel("Vault", { exact: true }).click();
    await p.getByRole("option", { name: /Work vault/ }).click();
  }],
  ["agents-dark", "dark", 1440, 900, "agents", (p) => rail(p, "AI agents")],
  ["agents-install", "light", 1280, 800, "agents", async (p) => {
    await rail(p, "AI agents");
    await p.getByRole("tab", { name: "Install" }).click();
  }],
  ["agents-request", "dark", 1280, 800, "agents", async (p) => {
    await rail(p, "AI agents");
    await p.evaluate(() => globalThis.__mock.mcp.ask({}));
    await p.getByRole("dialog").waitFor();
  }],
  ["agents-pt", "light", 1280, 800, "agents&locale=pt-BR", (p) => rail(p, "Agentes de IA")],
  ["tunnels", "dark", 1280, 800, "", (p) => rail(p, /tunnels/i)],
  ["snippets", "light", 1280, 800, "", (p) => rail(p, /snippets/i)],
  ["identities", "dark", 1280, 800, "", (p) => rail(p, /identities/i)],
  ["sync-light", "light", 1280, 1000, "", (p) => rail(p, /sync/i)],
  ["sync-dark", "dark", 1280, 1000, "empty", (p) => rail(p, /sync/i)],
  ["preferences", "dark", 1280, 900, "", (p) => rail(p, /preferences/i)],
  ["palette", "dark", 1280, 800, "", async (p) => {
    await p.keyboard.press("Control+K");
    await p.keyboard.type("web");
  }],
  ["host-form", "light", 1280, 900, "", async (p) => {
    await p.getByRole("button", { name: /new host/i }).first().click();
    await p.getByRole("dialog").waitFor();
  }],
  ["database-edit", "light", 1280, 800, "", async (p) => {
    await database(p);
    await p.waitForTimeout(400);
    const box = await p.locator("canvas").first().boundingBox();
    await p.mouse.dblclick(box.x + 430, box.y + 40);
    await p.keyboard.press("Control+A");
    await p.keyboard.type("refunded");
    await p.keyboard.press("Enter");
    await p.mouse.click(box.x + 20, box.y + 90);
    await p.keyboard.press("Delete");
    await p.locator("[data-test=review]").click();
  }],
  ["database-danger", "dark", 1280, 800, "", async (p) => {
    await cardAction(p, "db-primary", /database/i);
    await p.locator(".cm-content").first().click();
    await p.keyboard.type("DELETE FROM customers; DROP TABLE coupons");
    await p.keyboard.press("Escape");
    await p.keyboard.press("Control+Shift+Enter");
    await p.getByRole("dialog").waitFor();
  }],
  ["database-structure", "dark", 1280, 800, "", async (p) => {
    await database(p);
    for (const name of ["public", /tables/i, "orders", /columns/i]) {
      await p.getByRole("treeitem", { name }).first().click();
      await p.keyboard.press("ArrowRight");
      await p.waitForTimeout(250);
    }
  }],
  ["database-redis", "dark", 1280, 800, "", async (p) => {
    await openDb(p, "cache");
    await openNode(p, "db0", /^keys/i);
    await p.getByRole("treeitem", { name: /cart:1042/ }).dblclick();
  }],
  ["database-mongodb", "light", 1280, 800, "", async (p) => {
    await openDb(p, "catalog");
    await openNode(p, "shop", /collections/i);
    await p.getByRole("treeitem", { name: /orders/ }).dblclick();
  }],
  ["database-mongodb-form", "dark", 1280, 900, "", async (p) => {
    await p.locator("aside").getByText("catalog", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: /^edit/i }).click();
    await p.getByRole("dialog").getByRole("combobox", { name: "Type" }).click();
  }],
  ["database-export", "dark", 1280, 800, "", async (p) => {
    await database(p);
    await p.getByRole("button", { name: /export/i }).first().click();
  }],
  ["database-form", "dark", 1280, 900, "", async (p) => {
    await p.locator("aside").getByText("shop (primary)").click({ button: "right" });
    await p.getByRole("menuitem", { name: /^edit/i }).click();
  }],
  ["files-compare", "light", 1280, 800, "", async (p) => {
    await files(p);
    await p.getByRole("button", { name: /compare/i }).first().click();
    await p.getByRole("dialog").locator(".btn-primary").first().click();
  }],
  ["files-permissions", "dark", 1280, 800, "", async (p) => {
    await files(p);
    await p.getByText("artisan").first().click({ button: "right" });
    await p.waitForTimeout(200);
    await p.getByRole("menuitem", { name: /permission/i }).click();
  }],
  ["files-menu", "light", 1280, 800, "", async (p) => {
    await files(p);
    await p.getByText("orders-migration.sql").first().click({ button: "right" });
  }],
  ["editor", "dark", 1280, 800, "", async (p) => {
    await files(p);
    await p.getByText("nginx.conf").first().dblclick();
    await p.locator(".cm-content").first().waitFor();
  }],
  ["tunnel-form", "light", 1280, 800, "", async (p) => {
    await rail(p, /tunnels/i);
    await p.getByRole("button", { name: /new tunnel/i }).click();
  }],
  ["snippet-review", "dark", 1280, 800, "", async (p) => {
    await rail(p, /snippets/i);
    await p.getByRole("button", { name: "Run" }).first().click();
    const d = p.getByRole("dialog");
    await d.getByText("web-01", { exact: true }).click();
    await d.getByText("shop-staging", { exact: true }).click();
    await d.locator("footer .btn-primary").click();
  }],
  ["import", "dark", 1280, 800, "", (p) => p.getByRole("button", { name: "Import", exact: true }).click()],
  ["import-ssh", "light", 1280, 800, "empty", async (p) => {
    await p.getByRole("button", { name: "Import", exact: true }).click();
    await p.getByRole("dialog").getByRole("button", { name: /^SSH config/ }).click();
  }],
  ["tunnels-empty", "dark", 1280, 800, "empty", (p) => rail(p, /tunnels/i)],
  ["sync-setup", "dark", 1280, 900, "empty", async (p) => {
    await rail(p, /sync/i);
    await p.getByRole("button", { name: "Set up" }).click();
  }],
  ["verification-2fa", "light", 1280, 800, "", (p) => p.evaluate(() => globalThis.__mock.emit("ssh:auth-prompt", {
    requestId: "r2",
    prompt: { hostLabel: "bastion", name: "", instructions: "Open your authenticator app.", prompts: [{ label: "Verification code:", echo: true }] },
  }))],
  ["key-changed", "dark", 1280, 800, "", (p) => cardAction(p, "gitea", /terminal/i)],
  ["key-new", "light", 1280, 800, "", (p) => p.evaluate(() => globalThis.__mock.emit("ssh:host-key", {
    requestId: "r1",
    info: { address: "staging.shop.example.com", port: 2222, algorithm: "ssh-ed25519", fingerprint: "SHA256:mVx8Zq1n0R4kM2dGf7TtYpWc5aLsJb9eHoUi3NQvXyE", publicKey: "ssh-ed25519 AAAAC3Nza" },
  }))],
  ["apis", "dark", 1280, 800, "", (p) => rail(p, "APIs")],
  ["apis-light", "light", 1280, 800, "", (p) => rail(p, "APIs")],
  ["apis-empty", "light", 1280, 800, "empty", (p) => rail(p, "APIs")],
  ["api-dark", "dark", 1440, 900, "", async (p) => {
    await request(p, "List orders");
    await send(p);
  }],
  ["api-light", "light", 1440, 900, "", async (p) => {
    await request(p, "Create an order");
    await send(p);
  }],
  ["api-pt", "light", 1280, 800, "locale=pt-BR", async (p) => {
    await request(p, "Cancel an order");
    await send(p);
  }],
  ["api-narrow", "dark", 900, 640, "", async (p) => {
    await request(p, "List orders");
    await send(p);
  }],
  ["api-import", "light", 1280, 900, "", async (p) => {
    await rail(p, "APIs");
    await p.getByRole("button", { name: "Import", exact: true }).click();
    await p.getByRole("button", { name: "Choose files" }).click();
    await p.getByRole("checkbox").first().waitFor();
  }],
  ["containers", "dark", 1440, 900, "", async (p) => {
    await rail(p, "Containers");
    await p.getByRole("button", { name: "Show shop-api-1" }).click();
    await p.getByRole("log").getByText("POST /orders").first().waitFor();
    // The use of CPU needs two readings.
    await p.waitForTimeout(3200);
  }],
  ["dashboards", "light", 1280, 800, "", (p) => rail(p, "Dashboards")],
  ["dashboard-dark", "dark", 1440, 900, "", dashboard],
  ["dashboard-light", "light", 1440, 900, "", dashboard],
  ["keys-dark", "dark", 1280, 800, "", (p) => rail(p, "Keys")],
  ["keys-light", "light", 1280, 800, "", (p) => rail(p, "Keys")],
  ["remote-desktop-form", "dark", 1280, 900, "", async (p) => {
    await p.locator("aside").getByText("office-pc", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: /^edit/i }).click();
    await p.getByRole("dialog").waitFor();
  }],
  ["api-environments", "dark", 1280, 800, "", async (p) => {
    await rail(p, "APIs");
    await p.getByRole("tab", { name: "Environments" }).click();
    await p.getByRole("button", { name: /^Staging/ }).click();
    await p.getByRole("button", { name: "Value of token", exact: true }).click();
  }],
  ["api-collection", "light", 1280, 860, "", async (p) => {
    await p.locator("aside").getByText("Shop API", { exact: true }).click({ button: "right" });
    await p.getByRole("menuitem", { name: "Edit", exact: true }).click();
  }],
  ["api-runner-setup", "light", 1280, 800, "", async (p) => {
    await rail(p, "APIs");
    await p.getByRole("button", { name: "Run Shop API" }).click();
  }],
  ["api-runner", "dark", 1440, 900, "", async (p) => {
    await rail(p, "APIs");
    await p.getByRole("button", { name: "Run Shop API" }).click();
    await p.getByLabel("Iterations").fill("2");
    await p.getByRole("button", { name: /^Run \d+ requests$/ }).click();
    await p.getByRole("button", { name: "Export report" }).waitFor({ timeout: 20_000 });
  }],
  ["git-pt", "light", 1280, 800, "locale=pt-BR", (p) => rail(p, /^Git/)],
  ["git-pull-pt", "dark", 1280, 800, "locale=pt-BR", async (p) => {
    await rail(p, /^Git/);
    await p.getByRole("button", { name: /Cache the product search/ }).click();
  }],
  ["git-project-pt", "light", 1280, 800, "locale=pt-BR", async (p) => {
    await rail(p, /^Git/);
    await p.getByRole("tab", { name: "Projetos", exact: true }).click();
    await p.getByRole("button", { name: /platform\/storefront/ }).click();
  }],
  ["git-account-pt", "dark", 1280, 800, "locale=pt-BR", async (p) => {
    await rail(p, /^Git/);
    await p.getByRole("button", { name: "Adicionar conta", exact: true }).first().click();
  }],
];

const browser = await chromium.launch({ channel: process.env.BROWSER ?? "chrome", headless: true, args: ["--enable-unsafe-swiftshader"] });
let failed = 0;
const queue = scenes.filter(([name]) => !only || new RegExp(only).test(name));
await Promise.all(
  Array.from({ length: 4 }, async () => {
    for (let s = queue.shift(); s; s = queue.shift()) {
      const [name, theme, width, height, query, steps] = s;
      const context = await browser.newContext({ viewport: { width, height }, reducedMotion: "reduce", colorScheme: theme === "light" ? "light" : "dark", locale: "en-US" });
      await context.addInitScript(() => Object.freeze(Object.prototype));
      const page = await context.newPage();
      const problems = [];
      page.on("console", (m) => ["error", "warning"].includes(m.type()) && problems.push(m.text()));
      page.on("pageerror", (e) => problems.push(e.message));
      try {
        await page.goto(`${BASE}?theme=${theme}&${query}`);
        await page.waitForSelector(query.includes("state=") ? "input" : "nav", { timeout: 40_000 });
        await page.waitForTimeout(400);
        await steps?.(page);
        await page.waitForTimeout(900);
      } catch (e) {
        failed++;
        problems.push(`STEPS: ${e.message.split("\n").slice(0, 4).join(" | ")}`);
      }
      await page.screenshot({ path: `${OUT}/${name}.png` });
      console.log(problems.length ? `x ${name}\n   ${[...new Set(problems)].join("\n   ")}` : `ok ${name}`);
      await context.close();
    }
  }),
);
await browser.close();
process.exitCode = failed ? 1 : 0;
