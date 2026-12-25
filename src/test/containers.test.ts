import { mockIPC, clearMocks } from "@tauri-apps/api/mocks";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { effectScope, nextTick, ref } from "vue";
import type { ContainerEngineInfo } from "@/ipc/bindings/ContainerEngineInfo";
import type { ContainerEvent } from "@/ipc/bindings/ContainerEvent";
import type { ContainerItem } from "@/ipc/bindings/ContainerItem";
import type { ContainerLogLine } from "@/ipc/bindings/ContainerLogLine";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import type { TerminalSource } from "@/ipc/commands";
import { hostMenu } from "@/lib/actions";
import { actOn } from "@/lib/containers/actions";
import { chooseEngine, engineOfHost, startHelp, terminalHostId } from "@/lib/containers/engine";
import { accepts, asksFirst, groupContainers, portViews } from "@/lib/containers/list";
import { cleanLine, LogBuffer, logText, matchingRows, MAX_LINES, splitMatches } from "@/lib/containers/logs";
import { removable, resourceRows } from "@/lib/containers/resources";
import { retryDelay, useWatch } from "@/lib/containers/use-watch";
import { newHost } from "@/lib/defaults";
import { pageAvailable } from "@/lib/nav";
import { paneInfo } from "@/lib/pane-info";
import { restoreSession } from "@/lib/session-restore";
import { parseLayout } from "@/lib/workspace";
import { useContainers } from "@/stores/containers";
import { useEntities } from "@/stores/entities";
import { usePrefs } from "@/stores/prefs";
import { DECK_TAB, useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

type Args = Record<string, unknown>;
let calls: [string, Args][] = [];
let handlers: Record<string, (a: Args) => unknown> = {};
beforeEach(() => {
  setActivePinia(createPinia());
  calls = [];
  handlers = {};
  localStorage.clear();
  mockIPC((cmd, args) => {
    calls.push([cmd, args as Args]);
    return handlers[cmd]?.(args as Args);
  });
});
afterEach(() => clearMocks());
const sent = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);

const local: ContainerSource = { place: { type: "local" }, engine: "docker" };
const wsl: ContainerSource = { place: { type: "wsl", distro: "Ubuntu" }, engine: "docker" };
const remote: ContainerSource = { place: { type: "host", hostId: "h" }, engine: "podman" };
const info = (source: ContainerSource, state: ContainerEngineInfo["state"]): ContainerEngineInfo => ({ source, state, version: null });
const item = (name: string, patch: Partial<ContainerItem> = {}): ContainerItem => ({ id: `id-${name}`, name, image: "alpine", state: "running", health: null, status: "Up", createdAt: 0, ports: [], project: null, service: null, ...patch });
const production = () => void useEntities().lists.host.push({ ...newHost(), id: "h", name: "web", environment: "production" });

describe("engine on screen", () => {
  it("is the first that is ready, or the first of all", () => {
    expect(chooseEngine([], null)).toBeNull();
    expect(chooseEngine([info(local, "stopped"), info(wsl, "asleep")], null)).toEqual({ source: local, fixed: false });
    expect(chooseEngine([info(local, "stopped"), info(remote, "ready")], null)).toEqual({ source: remote, fixed: true });
  });
  it("does not change by itself once it was used, even if it stops or goes away", () => {
    const used = chooseEngine([info(local, "ready"), info(remote, "ready")], null);
    expect(chooseEngine([info(local, "stopped"), info(remote, "ready")], used)).toBe(used);
    expect(chooseEngine([info(remote, "ready")], used)).toBe(used);
  });
  it("of a host is the one that is ready", () => {
    const docker = { ...remote, engine: "docker" as const };
    expect(engineOfHost([info(docker, "stopped"), info(remote, "ready")], "h")?.source).toBe(remote);
    expect(engineOfHost([info(local, "ready")], "h")).toBeUndefined();
  });
  it("says how to start it where it is", () => {
    expect(startHelp(local, true)).toEqual({ type: "desktop" });
    expect(startHelp(local, false)).toEqual({ type: "command", command: "sudo systemctl start docker" });
    expect(startHelp(wsl, true)).toEqual({ type: "command", command: "sudo systemctl start docker" });
    expect(startHelp(remote, true)).toEqual({ type: "command", command: "systemctl --user enable --now podman.socket" });
  });
});

describe("container list", () => {
  const all = [item("shop-web-1", { project: "shop", service: "web", image: "nginx:1" }), item("alone"), item("shop-job-1", { project: "shop", service: "job", state: "exited" }), item("a-1", { project: "a", service: "x" })];
  it("groups by project, with the loose ones at the end", () => {
    expect(groupContainers(all).map((g) => [g.project, g.items.map((c) => c.name)])).toEqual([["a", ["a-1"]], ["shop", ["shop-job-1", "shop-web-1"]], [null, ["alone"]]]);
  });
  it("filters by every word, and the project still knows all of its containers", () => {
    const [shop, ...rest] = groupContainers(all, "shop NGINX");
    expect(rest).toEqual([]);
    expect([shop.items.length, shop.all.length]).toEqual([1, 2]);
    expect(groupContainers(all, "", true).flatMap((g) => g.items).some((c) => c.state === "exited")).toBe(false);
    expect(groupContainers(all, "nothing")).toEqual([]);
  });
  it("only offers what the state accepts", () => {
    const of = (state: ContainerItem["state"]) => (["start", "stop", "restart", "remove"] as const).filter((a) => accepts(item("x", { state }), a));
    expect(of("running")).toEqual(["stop", "restart", "remove"]);
    expect(of("restarting")).toEqual(["stop", "restart", "remove"]);
    expect(of("exited")).toEqual(["start", "remove"]);
    expect(of("removing")).toEqual([]);
  });
  it("shows each port once and opens only what this computer reaches", () => {
    const ports = [{ address: null, publicPort: null, privatePort: 443, protocol: "tcp" }, ...["0.0.0.0", "::"].map((address) => ({ address, publicPort: 8080, privatePort: 80, protocol: "tcp" })), { address: "0.0.0.0", publicPort: 53, privatePort: 53, protocol: "udp" }];
    expect(portViews(ports, local.place).map((p) => [p.label, p.url])).toEqual([["53→53/udp", null], ["8080→80", "http://localhost:8080"], ["443", null]]);
    expect(portViews(ports, remote.place).every((p) => p.url === null)).toBe(true);
    const odd = (address: string) => portViews([{ address, publicPort: 1, privatePort: 1, protocol: "tcp" }], local.place)[0].url;
    expect([odd("192.168.0.5"), odd("evil.example/#")]).toEqual(["http://192.168.0.5:1", "http://localhost:1"]);
  });
  it("asks before removing, and before stopping in production", () => {
    expect(asksFirst("remove", "none")).toBe(true);
    expect([asksFirst("stop", "staging"), asksFirst("restart", "none")]).toEqual([false, false]);
    expect([asksFirst("stop", "production"), asksFirst("restart", "production"), asksFirst("start", "production")]).toEqual([true, true, false]);
  });
});

describe("actions", () => {
  it("send no confirmation on this computer, and tell what failed", async () => {
    const error = { code: "conflict", message: "busy", detail: null };
    handlers.container_action = (a) => (a.ids as string[]).map((id, i) => ({ id, error: i ? error : null }));
    const store = useContainers();
    const running = actOn(local, [item("a"), item("b"), item("c", { state: "exited" })], "stop");
    expect([...store.busy.keys()]).toEqual(["id-a", "id-b"]);
    expect(await running).toEqual([{ id: "id-b", name: "b", error }]);
    expect(store.busy.size).toBe(0);
    expect(sent("container_action")[0]).toMatchObject({ confirmed: false, ids: ["id-a", "id-b"] });
  });
  it("ask in production and only then go with the confirmation", async () => {
    production();
    const confirm = vi.spyOn(useUi(), "confirm").mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    handlers.container_action = () => [];
    expect(await actOn(remote, [item("a")], "stop")).toBeNull();
    expect(sent("container_action")).toEqual([]);
    await actOn(remote, [item("a")], "stop");
    expect(sent("container_action")[0].confirmed).toBe(true);
    expect(confirm.mock.calls[0][0].body).toContain("web");
  });
  it("ask when the core still wants a confirmation", async () => {
    const confirm = vi.spyOn(useUi(), "confirm").mockResolvedValue(true);
    handlers.container_action = (a) => {
      // eslint-disable-next-line @typescript-eslint/only-throw-error
      if (!a.confirmed) throw { code: "confirmationRequired", message: "", detail: null };
      return [];
    };
    expect(await actOn(local, [item("a")], "restart")).toEqual([]);
    expect(confirm).toHaveBeenCalledTimes(1);
    expect(sent("container_action").map((a) => a.confirmed)).toEqual([false, true]);
  });
  it("force the removal only of what runs, and say so", async () => {
    const confirm = vi.spyOn(useUi(), "confirm").mockResolvedValue(true);
    handlers.container_action = () => [];
    await actOn(local, [item("a")], "remove");
    await actOn(local, [item("b", { state: "exited" })], "remove");
    expect(sent("container_action").map((a) => a.action)).toEqual([{ type: "remove", force: true }, { type: "remove", force: false }]);
    expect(confirm.mock.calls.map(([o]) => o.body?.includes("by force"))).toEqual([true, false]);
  });
});

describe("logs", () => {
  const line = (text: string, time: number | null = null, stream: ContainerLogLine["stream"] = "stdout"): ContainerLogLine => ({ stream, time, text });
  const texts = (b: LogBuffer) => b.chunks.flatMap((c) => c.rows).map((r) => (r.kind === "gap" ? "GAP" : r.text));
  it("clean what would act on a terminal", () => {
    expect(cleanLine("\x1b[1;31mred\x1b[0m \x1b]0;title\x07ok\x1b]8;;http://x\x1b\\link")).toBe("red oklink");
    expect(cleanLine("10%\r50%\r100%\r")).toBe("100%");
    expect(cleanLine("a\tb\x00\x08\u202ec\x1b[3")).toBe("a\tbc");
    expect(cleanLine("<b>x</b>")).toBe("<b>x</b>");
    expect(cleanLine("x".repeat(100_000)).length).toBeLessThan(20_000);
  });
  it("keep a limit, and only the last block is replaced", () => {
    const b = new LogBuffer();
    b.push([line("0")]);
    b.push(Array.from({ length: 300 }, (_, i) => line(String(i + 1))));
    const [first] = b.chunks;
    b.push([line("301")]);
    expect(b.chunks[0]).toBe(first);
    b.push(Array.from({ length: MAX_LINES * 3 }, (_, i) => line(`n${i}`)));
    expect(b.size).toBeGreaterThanOrEqual(MAX_LINES);
    expect(b.size).toBeLessThan(MAX_LINES + 200);
    expect(texts(b).at(-1)).toBe(`n${MAX_LINES * 3 - 1}`);
  });
  it("do not repeat what comes again after a restart", () => {
    const b = new LogBuffer();
    b.push([line("a", 1), line("b", 2), line("b", 2)]);
    b.resume();
    b.push([line("a", 1), line("b", 2)]);
    b.push([line("b", 2), line("b", 2), line("c", 3)]);
    expect(texts(b)).toEqual(["a", "b", "b", "b", "c"]);
    b.clear();
    b.resume();
    b.push([line("b", 2), line("c", 3), line("d", 4)]);
    expect(texts(b)).toEqual(["d"]);
  });
  it("without times, compare the lines themselves", () => {
    const b = new LogBuffer();
    b.push([line("a"), line("b")]);
    b.resume();
    b.push([line("a"), line("b"), line("c")]);
    expect(texts(b)).toEqual(["a", "b", "c"]);
  });
  it("mark where lines may be missing", () => {
    const b = new LogBuffer();
    b.push([line("a", 1)]);
    b.resume();
    b.push([line("z", 900)]);
    expect(texts(b)).toEqual(["a", "GAP", "z"]);
    expect(logText(b.chunks, true)).toBe("1970-01-01T00:00:00.001Z a\n1970-01-01T00:00:00.900Z z");
  });
  it("find text, not patterns", () => {
    expect(splitMatches("a.b A.B axb", "a.b")).toEqual(["", "a.b", " ", "A.B", " axb"]);
    const b = new LogBuffer();
    b.push([line("one"), line("two"), line("ONE more")]);
    expect(matchingRows(b.chunks, "one")).toHaveLength(2);
    expect(matchingRows(b.chunks, "")).toEqual([]);
  });
});

it("what is in use or comes with the engine cannot be removed", () => {
  const rows = resourceRows({ images: [], volumes: [], networks: [{ id: "1", name: "bridge", driver: "bridge", project: null, inUse: false, builtIn: true }, { id: "2", name: "x", driver: "bridge", project: null, inUse: true, builtIn: false }, { id: "3", name: "y", driver: "bridge", project: null, inUse: false, builtIn: false }] }, "network");
  expect(rows.filter(removable).map((r) => r.id)).toEqual(["3"]);
});

describe("what leads to the page", () => {
  it("exists only with an engine, and a failure does not hide it", async () => {
    const store = useContainers();
    const host = { ...newHost(), id: "h", name: "web" };
    const offered = () => hostMenu(host).some((m) => m.label === "Containers");
    handlers.container_engines = () => [];
    await store.start();
    expect(sent("container_engines")).toEqual([{ refresh: false }, { refresh: true }]);
    expect([pageAvailable("containers"), pageAvailable("tunnels"), offered()]).toEqual([false, true, false]);
    store.set([info(remote, "asleep")]);
    expect([pageAvailable("containers"), offered()]).toEqual([true, true]);
    handlers.container_engines = () => Promise.reject(new Error("no"));
    await store.refresh(true).catch(() => undefined);
    expect(pageAvailable("containers")).toBe(true);
  });
  it("news from the core win over an older answer", async () => {
    const store = useContainers();
    let answer: (list: ContainerEngineInfo[]) => void = () => undefined;
    handlers.container_engines = () => new Promise((r) => (answer = r));
    const looking = store.refresh(true);
    store.set([info(local, "ready")]);
    await vi.waitFor(() => expect(sent("container_engines")).toHaveLength(1));
    answer([]);
    await looking;
    expect(store.available).toBe(true);
  });
});

describe("following an engine", () => {
  const send = (a: Args, e: ContainerEvent) => (a.channel as { onmessage: (m: unknown) => void }).onmessage(e);
  it("does not turn on what is off, stops when hidden and ignores what comes late", async () => {
    const store = useContainers();
    store.set([info(wsl, "asleep")]);
    handlers.container_watch = () => new Promise(() => undefined);
    const shown = ref(true);
    const scope = effectScope();
    const watched = scope.run(() => useWatch(() => store.current, () => shown.value, () => undefined))!;
    await nextTick();
    expect(sent("container_watch")).toEqual([]);
    watched.open();
    await nextTick();
    const [first] = sent("container_watch");
    expect(sent("container_watch")).toHaveLength(1);
    send(first, { type: "list", containers: [item("a")] });
    store.set([info(wsl, "ready")]);
    await nextTick();
    expect([watched.phase.value, sent("container_watch").length]).toEqual(["live", 1]);
    shown.value = false;
    await nextTick();
    expect(sent("op_cancel")).toEqual([{ opId: first.opId }]);
    send(first, { type: "list", containers: [] });
    expect(watched.items.value).toHaveLength(1);
    // Turned off while hidden: coming back does not turn it on.
    store.set([info(wsl, "asleep")]);
    shown.value = true;
    await nextTick();
    expect(sent("container_watch")).toHaveLength(1);
    scope.stop();
  });
  it("waits longer at each attempt, up to a limit", () => {
    expect([0, 1, 2, 20].map(retryDelay)).toEqual([1000, 2000, 4000, 30_000]);
  });
});

describe("terminal in a container", () => {
  const source: TerminalSource = { type: "container", source: remote, containerId: "abc", name: "api" };
  it("has the name of the container and the marks of the host", () => {
    production();
    expect(paneInfo({ kind: "terminal", source })).toMatchObject({ title: "api", subtitle: "web · Podman", env: "production", hostId: "h" });
    expect([terminalHostId(source), terminalHostId({ ...source, source: local })]).toEqual(["h", null]);
  });
  it("is saved with the workspace, and comes back without connecting by itself", async () => {
    const saved = (s: unknown) => ({ version: 1, active: 0, tabs: [{ root: { type: "leaf", id: "x", pane: { kind: "terminal", source: s } } }] });
    expect(parseLayout(saved(source))?.tabs[0].root).toMatchObject({ pane: { source } });
    expect(parseLayout(saved({ ...source, source: { place: { type: "wsl" }, engine: "docker" } }))?.tabs).toEqual([]);
    usePrefs().value = { ...usePrefs().value, restoreSession: true };
    handlers.session_get = () => saved(source);
    await restoreSession();
    expect([useTabs().tabs.length, useTabs().activeId]).toEqual([2, DECK_TAB]);
  });
});
