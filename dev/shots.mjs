/**
 * Percorre a interface no simulador e salva os screenshots de docs/screenshots/.
 * Uso: `pnpm dev:mock` em um terminal e `pnpm shots [filtro]` em outro.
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
  await cardAction(p, "web-01", /arquivos|files/i);
  await p.getByText("artisan").first().waitFor();
};
const database = async (p, sql = "SELECT * FROM public.pedidos;") => {
  await cardAction(p, "db-primary", /banco|database/i);
  await p.locator(".cm-content").first().waitFor();
  await p.locator(".cm-content").first().click();
  await p.keyboard.type(sql);
  await p.keyboard.press("Escape");
  await p.keyboard.press("Control+Enter");
  await p.locator("canvas").first().waitFor();
};

/** [nome, tema, largura, altura, query, passos] */
const scenes = [
  ["cofre-criar", "light", 1280, 800, "state=missing"],
  ["cofre-kit", "dark", 1280, 800, "state=missing", async (p) => {
    const pw = p.locator("input[type=password]");
    await pw.nth(0).fill("uma senha bem longa 2026");
    await pw.nth(1).fill("uma senha bem longa 2026");
    await p.locator("form button[type=submit]").click();
    await p.locator("[data-test=kit]").waitFor();
  }],
  ["cofre-bloqueado", "dark", 1280, 800, "state=locked"],
  ["deck-escuro", "dark", 1440, 900, ""],
  ["deck-claro", "light", 1440, 900, ""],
  ["deck-estreito", "dark", 860, 640, ""],
  ["deck-vazio", "light", 1280, 800, "empty"],
  ["deck-en", "light", 1280, 800, "locale=en"],
  ["terminal-dividido", "dark", 1440, 900, "", async (p) => {
    await terminal(p);
    await p.keyboard.press("Control+Shift+D");
    await p.waitForTimeout(900);
    await p.keyboard.type("ls\r");
  }],
  ["terminal-claro", "light", 1280, 800, "", terminal],
  ["arquivos-escuro", "dark", 1440, 900, "transfers", files],
  ["arquivos-claro", "light", 1280, 800, "transfers", files],
  ["arquivos-estreito", "dark", 900, 640, "", files],
  ["banco-escuro", "dark", 1440, 900, "", database],
  ["banco-claro", "light", 1440, 900, "", database],
  ["banco-erro", "dark", 1280, 800, "", async (p) => {
    await database(p);
    await p.locator(".cm-content").first().click();
    await p.keyboard.press("Control+A");
    await p.keyboard.type("SELECT * FROM erro;");
    await p.keyboard.press("Control+Enter");
  }],
  ["tuneis", "dark", 1280, 800, "", (p) => rail(p, /túneis/i)],
  ["snippets", "light", 1280, 800, "", (p) => rail(p, /snippets/i)],
  ["identidades", "dark", 1280, 800, "", (p) => rail(p, /identidades/i)],
  ["sync-claro", "light", 1280, 1000, "", (p) => rail(p, /sync|sincroniza/i)],
  ["sync-escuro", "dark", 1280, 1000, "empty", (p) => rail(p, /sync|sincroniza/i)],
  ["preferencias", "dark", 1280, 900, "", (p) => rail(p, /prefer|config/i)],
  ["paleta", "dark", 1280, 800, "", async (p) => {
    await p.keyboard.press("Control+K");
    await p.keyboard.type("web");
  }],
  ["host-formulario", "light", 1280, 900, "", async (p) => {
    await p.getByRole("button", { name: /novo host/i }).first().click();
    await p.getByRole("dialog").waitFor();
  }],
  ["banco-edicao", "light", 1280, 800, "", async (p) => {
    await database(p);
    await p.waitForTimeout(400);
    const box = await p.locator("canvas").first().boundingBox();
    await p.mouse.dblclick(box.x + 430, box.y + 40);
    await p.keyboard.press("Control+A");
    await p.keyboard.type("estornado");
    await p.keyboard.press("Enter");
    await p.mouse.click(box.x + 20, box.y + 90);
    await p.keyboard.press("Delete");
    await p.locator("[data-test=review]").click();
  }],
  ["banco-perigo", "dark", 1280, 800, "", async (p) => {
    await cardAction(p, "db-primary", /banco/i);
    await p.locator(".cm-content").first().click();
    await p.keyboard.type("DELETE FROM clientes; DROP TABLE cupons");
    await p.keyboard.press("Escape");
    await p.keyboard.press("Control+Shift+Enter");
    await p.getByRole("dialog").waitFor();
  }],
  ["banco-estrutura", "dark", 1280, 800, "", async (p) => {
    await database(p);
    for (const name of ["public", /tabelas/i, "pedidos", /colunas/i]) {
      await p.getByRole("treeitem", { name }).first().click();
      await p.keyboard.press("ArrowRight");
      await p.waitForTimeout(250);
    }
  }],
  ["banco-exportar", "dark", 1280, 800, "", async (p) => {
    await database(p);
    await p.getByRole("button", { name: /exportar/i }).first().click();
  }],
  ["banco-formulario", "dark", 1280, 900, "", async (p) => {
    await p.locator("aside").getByText("loja (primário)").click({ button: "right" });
    await p.getByRole("menuitem", { name: /editar/i }).click();
  }],
  ["arquivos-comparar", "light", 1280, 800, "", async (p) => {
    await files(p);
    await p.getByRole("button", { name: /comparar/i }).first().click();
    await p.getByRole("dialog").locator(".btn-primary").first().click();
  }],
  ["arquivos-permissoes", "dark", 1280, 800, "", async (p) => {
    await files(p);
    await p.getByText("artisan").first().click({ button: "right" });
    await p.waitForTimeout(200);
    await p.getByRole("menuitem", { name: /permiss/i }).click();
  }],
  ["arquivos-menu", "light", 1280, 800, "", async (p) => {
    await files(p);
    await p.getByText("migracao-pedidos.sql").first().click({ button: "right" });
  }],
  ["editor", "dark", 1280, 800, "", async (p) => {
    await files(p);
    await p.getByText("nginx.conf").first().dblclick();
    await p.locator(".cm-content").first().waitFor();
  }],
  ["tunel-formulario", "light", 1280, 800, "", async (p) => {
    await rail(p, /túneis/i);
    await p.getByRole("button", { name: /novo túnel/i }).click();
  }],
  ["snippet-revisao", "dark", 1280, 800, "", async (p) => {
    await rail(p, /snippets/i);
    await p.getByRole("button", { name: "Executar" }).first().click();
    const d = p.getByRole("dialog");
    await d.getByText("web-01", { exact: true }).click();
    await d.getByText("loja-hml", { exact: true }).click();
    await d.locator("footer .btn-primary").click();
  }],
  ["importar-ssh", "light", 1280, 800, "empty", (p) => p.getByRole("button", { name: /importar/i }).first().click()],
  ["sync-configurar", "dark", 1280, 900, "empty", async (p) => {
    await rail(p, /sync|sincroniza/i);
    await p.getByRole("button", { name: "Configurar" }).click();
  }],
  ["verificacao-2fa", "light", 1280, 800, "", (p) => p.evaluate(() => globalThis.__mock.emit("ssh:auth-prompt", {
    requestId: "r2",
    prompt: { hostLabel: "bastion", name: "", instructions: "Abra o aplicativo autenticador.", prompts: [{ label: "Código de verificação:", echo: true }] },
  }))],
  ["chave-trocada", "dark", 1280, 800, "", (p) => cardAction(p, "gitea", /terminal/i)],
  ["chave-nova", "light", 1280, 800, "", (p) => p.evaluate(() => globalThis.__mock.emit("ssh:host-key", {
    requestId: "r1",
    info: { address: "hml.loja.exemplo.com.br", port: 2222, algorithm: "ssh-ed25519", fingerprint: "SHA256:mVx8Zq1n0R4kM2dGf7TtYpWc5aLsJb9eHoUi3NQvXyE", publicKey: "ssh-ed25519 AAAAC3Nza" },
  }))],
];

const browser = await chromium.launch({ channel: process.env.BROWSER ?? "chrome", headless: true, args: ["--enable-unsafe-swiftshader"] });
let failed = 0;
const queue = scenes.filter(([name]) => !only || new RegExp(only).test(name));
await Promise.all(
  Array.from({ length: 4 }, async () => {
    for (let s = queue.shift(); s; s = queue.shift()) {
      const [name, theme, width, height, query, steps] = s;
      const context = await browser.newContext({ viewport: { width, height }, reducedMotion: "reduce", colorScheme: theme, locale: "pt-BR" });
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
        problems.push(`PASSOS: ${e.message.split("\n").slice(0, 4).join(" | ")}`);
      }
      await page.screenshot({ path: `${OUT}/${name}.png` });
      console.log(problems.length ? `x ${name}\n   ${[...new Set(problems)].join("\n   ")}` : `ok ${name}`);
      await context.close();
    }
  }),
);
await browser.close();
process.exitCode = failed ? 1 : 0;
