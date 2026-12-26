/**
 * End to end of the containers on the real app (WebView2 + core), against the Docker of a WSL distribution and a disposable SSH
 * host with Docker and Podman of its own. Windows only, and it needs the network to prepare the host. The executable is the one of
 * `dev/e2e.mjs`:
 *   pnpm tauri build --no-bundle --config dev/e2e.conf.json
 * Usage: node dev/e2e-containers.mjs <path to portopus.exe>. Variables: PORTOPUS_TEST_WSL (default: Ubuntu-24.04), SHOTS_DIR=folder.
 * Only acts on what it creates, all named `portopus-e2e-*`. Uses a disposable data folder.
 */
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright-core";

const exe = process.argv[2];
assert(exe, "give the path to the executable");
const CDP = "http://127.0.0.1:9377";
const PASSWORD = "test master password";
const DISTRO = process.env.PORTOPUS_TEST_WSL ?? "Ubuntu-24.04";
const SSH_PORT = 42522;
const tag = `portopus-e2e-${Date.now().toString(36)}`;
const dir = mkdtempSync(join(tmpdir(), "portopus-e2e-containers-"));
const shots = process.env.SHOTS_DIR ?? join(dir, "shots");
mkdirSync(shots, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
assert(!(await fetch(`${CDP}/json/version`).catch(() => null)), "the debugging port is in use by another program");

/** The Docker of WSL, without a shell in between. */
const docker = (...args) => execFileSync("wsl.exe", ["-d", DISTRO, "-e", "docker", ...args], { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
const host = `${tag}-host`;
const inHost = (script) => docker("exec", host, "sh", "-c", script);
const stateOf = (name) => docker("inspect", "-f", "{{.State.Status}}", name);
/** Ends at once when asked to stop. */
const LOOP = "trap exit TERM; i=0; while true; do i=$((i+1)); echo line $i; echo warn $i >&2; sleep 1 & wait; done";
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

let child;
let browser;
let page;
const problems = [];
const ipc = (cmd, args = {}) =>
  page.evaluate(([c, a]) => globalThis.__TAURI_INTERNALS__.invoke(c, a).then((ok) => ({ ok }), (error) => ({ error })), [cmd, args]).then((r) => {
    if (r.error) throw Object.assign(new Error(`${cmd}: ${JSON.stringify(r.error)}`), r.error);
    return r.ok;
  });
const shot = (name) => page.screenshot({ path: join(shots, `${name}.png`) });
const dialog = () => page.getByRole("dialog").last();
const button = (name) => page.getByRole("button", { name, exact: true });
/** Of the page: the tab of the window may have the same name. */
const tab = (name) => page.getByRole("tab", { name, exact: true }).last().click();
const rail = () => page.getByRole("navigation").first().getByRole("button", { name: "Containers", exact: true });
const row = (name) => page.locator("[data-container]:visible", { has: button(`Show ${name}`) });
const engine = async (option) => {
  await page.getByLabel("Engine", { exact: true }).first().click();
  await page.getByRole("option", { name: option }).first().click();
};
const typed = async (text) => {
  await page.locator(".xterm-helper-textarea").last().focus();
  await page.keyboard.type(text);
  await page.keyboard.press("Enter");
};
/** The drawing of a terminal is a canvas: what was typed is checked by the file it leaves in the container. */
const terminalWrites = async (name, read) => {
  // Also in the details, when they are open.
  await button(`Terminal: ${name}`).first().click();
  await page.locator("[data-renderer]:visible").waitFor();
  await sleep(2500);
  await typed("test -t 0 && echo $((40+2)) > /tmp/typed");
  await eventually(`file written in ${name}`, () => read() === "42");
};

async function prepare() {
  docker("run", "-d", "--name", `${tag}-api`, "--label", `com.docker.compose.project=${tag}`, "--label", "com.docker.compose.service=api", "-e", "API_TOKEN=s3cret-value", "alpine", "sh", "-c", LOOP);
  docker("run", "-d", "--name", `${tag}-old`, "alpine", "true");
  docker("volume", "create", `${tag}-volume`);
  docker("run", "-d", "--privileged", "-v", "/var/lib/containers", "--name", host, "-p", `127.0.0.1:${SSH_PORT}:22`, "docker:29-dind");
  inHost("apk add -q openssh-server podman nftables && ssh-keygen -A >/dev/null && echo root:deck-test | chpasswd 2>/dev/null && echo PermitRootLogin yes >> /etc/ssh/sshd_config && /usr/sbin/sshd");
  docker("exec", "-d", host, "sh", "-c", "mkdir -p /run/podman && exec podman --cgroup-manager=cgroupfs system service --time=0 unix:///run/podman/podman.sock");
  await eventually("Docker of the host", () => inHost("docker info >/dev/null 2>&1 && test -S /run/podman/podman.sock && echo yes") === "yes", 40_000);
  inHost(`docker run -d --name remote-api alpine sh -c '${LOOP}'`);
  inHost(`podman --cgroup-manager=cgroupfs run -d --name pod-api docker.io/library/alpine sh -c '${LOOP}'`);
}

const wsl = { place: { type: "wsl", distro: DISTRO }, engine: "docker" };
const ctx = {};
const steps = {
  async "vault, and an icon that only appears with an engine"() {
    const fields = page.locator("input[type=password]");
    await fields.nth(0).fill(PASSWORD);
    await fields.nth(1).fill(PASSWORD);
    await page.keyboard.press("Enter");
    await page.locator("[data-test=kit]").waitFor();
    await page.getByRole("checkbox").first().click();
    await button("Continue").click();
    await rail().waitFor({ timeout: 30_000 });
    const engines = await ipc("container_engines", { refresh: false });
    assert(engines.some((e) => e.source.place.distro === DISTRO && e.state === "ready"), JSON.stringify(engines));
  },
  async "WSL: list by project, with CPU and memory"() {
    await rail().click();
    await row(`${tag}-api`).waitFor();
    assert.equal(await page.locator("[data-container]").count(), docker("ps", "-aq").split("\n").length);
    await page.getByText(tag, { exact: true }).first().waitFor();
    await eventually("statistics", async () => /\d%.*\d (MB|KB)/s.test(await row(`${tag}-api`).innerText()));
    await shot("01-list");
  },
  async "WSL: live logs, with the error output apart"() {
    await button(`Logs: ${tag}-api`).click();
    await page.getByText(/^warn \d+$/).first().waitFor();
    const count = Number(docker("logs", "--tail", "2", `${tag}-api`).match(/\d+/)[0]);
    await page.getByText(`line ${count + 3}`, { exact: true }).waitFor();
    await shot("02-logs");
  },
  async "WSL: values of the environment only on request"() {
    await tab("Environment");
    await page.getByText("API_TOKEN").waitFor();
    assert(!(await page.locator("body").innerText()).includes("s3cret-value"));
    await button("Show the value of API_TOKEN").click();
    await page.getByText("s3cret-value").waitFor();
  },
  async "WSL: stop, start and restart without asking"() {
    const name = `${tag}-api`;
    await button(`Stop ${name}`).click();
    await eventually("stopped", async () => stateOf(name) === "exited" && (await button(`Start ${name}`).count()));
    await button(`Start ${name}`).click();
    await eventually("started", async () => stateOf(name) === "running" && (await button(`Stop ${name}`).count()));
    const before = docker("inspect", "-f", "{{.State.StartedAt}}", name);
    await button(`Restart ${name}`).click();
    await eventually("restarted", () => docker("inspect", "-f", "{{.State.StartedAt}}", name) !== before && stateOf(name) === "running", 25_000);
  },
  async "WSL: a change made outside shows up by itself"() {
    docker("run", "-d", "--name", `${tag}-late`, "alpine", "sleep", "600");
    await row(`${tag}-late`).waitFor({ timeout: 5000 });
  },
  async "WSL: removing asks first, and the core insists"() {
    const name = `${tag}-late`;
    const id = docker("inspect", "-f", "{{.Id}}", name);
    await assert.rejects(ipc("container_action", { source: wsl, ids: [id], action: { type: "remove", force: true }, confirmed: false }), (e) => e.code === "confirmationRequired");
    await button(`Actions of ${name}`).click();
    await page.getByRole("menuitem", { name: "Remove" }).click();
    await dialog().getByText("stopped by force").waitFor();
    assert.equal(stateOf(name), "running");
    await dialog().getByRole("button", { name: "Remove", exact: true }).click();
    await row(name).waitFor({ state: "detached" });
    assert.throws(() => stateOf(name));
  },
  async "WSL: cleaning lists what is unused, volumes unchecked"() {
    await tab("Volumes");
    await page.getByText(`${tag}-volume`).waitFor();
    await button("Clean unused").click();
    await dialog().getByText(`${tag}-volume`).waitFor();
    assert.equal(await dialog().locator("input:checked, [role=checkbox][aria-checked=true]").count(), 0);
    await shot("03-clean");
    await dialog().getByText(`${tag}-volume`).click();
    const before = docker("volume", "ls", "-q").split("\n").length;
    await dialog().getByRole("button", { name: "Remove 1" }).click();
    await eventually("volume removed", () => !docker("volume", "ls", "-q").includes(`${tag}-volume`));
    assert.equal(docker("volume", "ls", "-q").split("\n").length, before - 1, "removed something else");
    await tab("Containers");
  },
  async "WSL: terminal inside the container"() {
    await terminalWrites(`${tag}-api`, () => docker("exec", `${tag}-api`, "cat", "/tmp/typed"));
  },
  async "host: found on connecting, Docker and Podman"() {
    const secretId = await ipc("secret_set", { id: null, value: "deck-test" });
    ctx.host = await ipc("entity_save", {
      kind: "host",
      value: {
        id: "", name: "srv-prod", protocol: "ssh", address: "127.0.0.1", port: SSH_PORT, groupId: null, tags: [], color: null, favorite: false, environment: "production", identityId: null, username: "root",
        auth: { methods: ["password"], passwordSecretId: secretId, keySecretId: null, keyPath: null, passphraseSecretId: null }, jumpHostIds: [], keepaliveSecs: 30, autoReconnect: true, startupCommand: null, notes: "",
      },
    });
    const connecting = ipc("file_list", { dir: { side: { type: "remote", hostId: ctx.host.id }, path: "/" } });
    const trust = page.getByRole("dialog").filter({ hasText: "SHA256:" });
    await trust.waitFor();
    await trust.locator(".btn-primary").click();
    await connecting;
    await eventually("engines of the host", async () => (await ipc("container_engines", { refresh: false })).filter((e) => e.source.place.hostId === ctx.host.id && e.state === "ready").length === 2);
  },
  async "host: stopping in production asks first"() {
    await rail().click();
    await engine(/srv-prod.*Docker/);
    await row("remote-api").waitFor();
    await button("Stop remote-api").click();
    await dialog().getByText("This is production, on srv-prod.").waitFor();
    assert.equal(inHost("docker inspect -f '{{.State.Status}}' remote-api"), "running");
    await shot("04-production");
    await dialog().getByRole("button", { name: "Stop", exact: true }).click();
    await eventually("stopped", () => inHost("docker inspect -f '{{.State.Status}}' remote-api") === "exited", 25_000);
    await button("Start remote-api").click();
    await eventually("started", async () => inHost("docker inspect -f '{{.State.Status}}' remote-api") === "running" && (await button("Terminal: remote-api").first().isEnabled()));
  },
  async "host: logs and terminal"() {
    await button("Logs: remote-api").click();
    await page.getByText(/^line \d+$/).first().waitFor();
    await terminalWrites("remote-api", () => inHost("docker exec remote-api cat /tmp/typed"));
  },
  async "host with Podman: list, logs, stop and terminal"() {
    const state = () => inHost("podman inspect -f '{{.State.Status}}' pod-api");
    await rail().click();
    await engine(/srv-prod.*Podman/);
    await row("pod-api").waitFor();
    await button("Logs: pod-api").click();
    await page.getByText(/^line \d+$/).first().waitFor();
    await shot("05-podman");
    await terminalWrites("pod-api", () => inHost("podman --cgroup-manager=cgroupfs exec pod-api cat /tmp/typed"));
    await rail().click();
    await button("Stop pod-api").click();
    await dialog().getByRole("button", { name: "Stop", exact: true }).click();
    await eventually("stopped", () => state() === "exited", 25_000);
  },
  async "host gone: the page says so"() {
    await engine(/srv-prod.*Docker/);
    await row("remote-api").waitFor();
    docker("stop", "-t", "1", host);
    await page.getByText(/Connection lost|is not connected|is not running/).first().waitFor();
    await shot("06-lost");
  },
  async "locking hides everything, unlocking brings it back"() {
    await engine(new RegExp(DISTRO));
    await row(`${tag}-api`).waitFor();
    await ipc("vault_lock");
    await page.locator("input[type=password]").first().waitFor();
    assert.equal(await page.locator("[data-container]").count(), 0);
    await assert.rejects(ipc("container_engines", { refresh: false }), (e) => e.code === "vaultLocked");
    await page.locator("input[type=password]").first().fill(PASSWORD);
    // A key sent while the window is still appearing is lost.
    await button("Unlock").click();
    await row(`${tag}-api`).waitFor();
  },
};

let failed = 0;
try {
  await prepare();
  child = spawn(exe, [], {
    env: { ...process.env, PORTOPUS_DATA_DIR: join(dir, "data"), WEBVIEW2_USER_DATA_FOLDER: join(dir, "webview"), PORTOPUS_LOG: "warn" },
    stdio: ["ignore", "inherit", "inherit"],
  });
  for (const end = Date.now() + 40_000; !page; await sleep(100)) {
    assert(child.exitCode === null, `the app exited with code ${child.exitCode}`);
    assert(Date.now() < end, "the app did not open");
    browser = await chromium.connectOverCDP(CDP, { timeout: 2000 }).catch(() => null);
    page = browser?.contexts()[0]?.pages()[0];
  }
  page.setDefaultTimeout(15_000);
  page.on("pageerror", (e) => problems.push(`pageerror: ${e.message}`));
  page.on("console", (m) => m.type() === "error" && problems.push(`console: ${m.text()}`));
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
} catch (e) {
  failed++;
  console.log(`FAILED to prepare: ${e.message}`);
} finally {
  for (const p of new Set(problems)) console.log(`page warning: ${p.slice(0, 300)}`);
  await browser?.close().catch(() => undefined);
  if (child) {
    try {
      execFileSync("taskkill", ["/PID", String(child.pid)], { stdio: "ignore" });
    } catch {
      /* already gone */
    }
    for (let i = 0; i < 100 && child.exitCode === null; i++) await sleep(100);
    if (child.exitCode === null) child.kill();
  }
  // By exact name: nothing else on this Docker is ours.
  for (const args of [...["api", "old", "late", "host"].map((n) => ["rm", "-f", "-v", `${tag}-${n}`]), ["volume", "rm", `${tag}-volume`]]) {
    try {
      docker(...args);
    } catch {
      /* already gone */
    }
  }
}
await sleep(500);
if (!failed) rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
console.log(failed ? `${failed} step(s) failed; screenshots in ${shots}` : "all passed");
process.exit(failed ? 1 : 0);
