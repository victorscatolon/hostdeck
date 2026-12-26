import { createPinia, setActivePinia } from "pinia";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { BoardAccount } from "@/ipc/bindings/BoardAccount";
import type { BoardLink } from "@/ipc/bindings/BoardLink";
import type { McpActivity } from "@/ipc/bindings/McpActivity";
import type { McpConfig } from "@/ipc/bindings/McpConfig";
import { itemsOf, withAccess, writable } from "@/lib/agents/areas";
import { clientsFor, systemOf } from "@/lib/agents/clients";
import { newDb, newHost } from "@/lib/defaults";
import { useEntities } from "@/stores/entities";
import { useMcp } from "@/stores/mcp";
import { useVault } from "@/stores/vault";

const core = vi.hoisted(() => ({ mcpConfigSet: vi.fn(), mcpConfigGet: vi.fn(), mcpStatus: vi.fn(), mcpActivity: vi.fn() }));
vi.mock("@/ipc/commands", async (original) => ({ ...(await original<object>()), ...core }));

const config: McpConfig = { port: 47613, grants: {}, newDashboards: false, approval: "always", localFolder: null, autoStart: false, keepUnlocked: false };
beforeEach(() => {
  setActivePinia(createPinia());
  vi.resetAllMocks();
});

describe("configuration of the programs", () => {
  const program = "C:\\Program Files\\Portopus\\portopus.exe";
  const code = (id: string, system: "windows" | "linux" = "windows", p = program) =>
    clientsFor({ program: p, args: ["--mcp"] }, system).find((c) => c.id === id)!.steps.map((s) => s.code).filter((c) => c !== undefined);

  it("quotes the path for the shell and escapes it in JSON", () => {
    expect(code("claudeCode")[0]).toBe(`claude mcp add --scope user --transport stdio portopus -- "${program}" --mcp`);
    expect(code("claudeCode", "linux", "/opt/it's/portopus")[0]).toContain(`-- '/opt/it'\\''s/portopus' --mcp`);
    expect(code("claudeCode", "linux", "/usr/bin/portopus")[0]).toContain("-- /usr/bin/portopus --mcp");
    expect(JSON.parse(code("cursor")[1])).toEqual({ mcpServers: { portopus: { command: program, args: ["--mcp"] } } });
    expect(JSON.parse(code("opencode")[1])).toEqual({ mcp: { servers: { portopus: { type: "local", command: [program, "--mcp"] } } } });
  });
  it("writes the path as it is in TOML", () => {
    expect(code("chatgpt")).toContain(`[mcp_servers.portopus]\ncommand = '${program}'\nargs = ['--mcp']\ntool_timeout_sec = 600`);
  });
  it("shows the folders of each system", () => {
    expect(code("cursor")[0]).toBe("%USERPROFILE%\\.cursor\\mcp.json");
    expect(code("cursor", "linux")[0]).toBe("~/.cursor/mcp.json");
    expect(systemOf("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)")).toBe("macos");
    expect(systemOf("Mozilla/5.0 (X11; Linux x86_64)")).toBe("linux");
  });
});

describe("access", () => {
  it("changes only the items asked for, in a copy", () => {
    const some = withAccess(config, "hosts", ["a", "b"], "write");
    expect(withAccess(some, "hosts", ["a"], null).grants).toEqual({ hosts: { b: "write" } });
    expect(some.grants.hosts).toEqual({ a: "write", b: "write" });
    expect(config.grants).toEqual({});
  });
  it("a database is production when its host is", () => {
    const { lists } = useEntities();
    lists.host = [{ ...newHost(), id: "h", environment: "production" }];
    lists.dbConnection = [{ ...newDb(), id: "d", name: "shop", hostId: "h", readOnly: true }];
    expect(itemsOf("databases")).toMatchObject([{ id: "d", env: "production", readOnly: true }]);
  });
  it("boards are allowed one by one, with the account they are from", () => {
    const { lists } = useEntities();
    lists.boardAccount = [{ id: "a", name: "Work" }] as BoardAccount[];
    lists.boardLink = [{ id: "b", accountId: "a", name: "Shop" }] as BoardLink[];
    expect(itemsOf("boards")).toEqual([{ id: "b", name: "Shop", detail: "Work", env: "none" }]);
    expect([writable("boards"), writable("sources")]).toEqual([true, false]);
  });
});

describe("store", () => {
  const line = (id: string, at: number, outcome: McpActivity["outcome"] = "done") => ({ id, at, outcome }) as McpActivity;
  it("updates a line in place and keeps the newest", () => {
    const mcp = useMcp();
    for (let i = 0; i < 510; i++) mcp.record(line(`${i}`, i, "running"));
    mcp.record(line("509", 509));
    expect(mcp.log).toHaveLength(500);
    expect(mcp.log[0]).toMatchObject({ id: "509", outcome: "done" });
  });
  it("two readings at the same time do not repeat the lines", async () => {
    useVault().status = { state: "unlocked", keychainAvailable: false, keychainEnabled: false };
    core.mcpStatus.mockResolvedValue({ running: true, port: 1, program: "", args: [], pending: [] });
    core.mcpConfigGet.mockResolvedValue(config);
    core.mcpActivity.mockResolvedValue([line("b", 2), line("a", 1)]);
    const mcp = useMcp();
    await Promise.all([mcp.load(), mcp.load()]);
    expect(mcp.log.map((a) => a.id)).toEqual(["b", "a"]);
  });
  it("saves in order and shows the last choice at once", async () => {
    const mcp = useMcp();
    const order: number[] = [];
    let release = () => {};
    core.mcpConfigSet.mockImplementationOnce((c: McpConfig) => new Promise<void>((r) => (release = () => (order.push(c.port), r()))));
    core.mcpConfigSet.mockImplementationOnce((c: McpConfig) => Promise.resolve(void order.push(c.port)));
    const first = mcp.save({ ...config, port: 1 });
    const second = mcp.save({ ...config, port: 2 });
    expect(mcp.config?.port).toBe(2);
    await Promise.resolve();
    await Promise.resolve();
    release();
    await Promise.all([first, second]);
    expect(order).toEqual([1, 2]);
  });
});
