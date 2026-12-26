/** Server for the AI agents in the simulator, with a few things an agent has already done. */
import type { McpActivity } from "@/ipc/bindings/McpActivity";
import type { McpAnswer } from "@/ipc/bindings/McpAnswer";
import type { McpConfig } from "@/ipc/bindings/McpConfig";
import type { McpRequest } from "@/ipc/bindings/McpRequest";
import type { ErrorCode } from "@/ipc/bindings/ErrorCode";

interface Context {
  params: URLSearchParams;
  emit: (event: string, payload: unknown) => void;
  fail: (code: ErrorCode, message?: string, detail?: string | null) => never;
}
const start = Date.now();
const line = (id: number, ago: number, patch: Partial<McpActivity>): McpActivity => ({ id: `a${id}`, at: start - ago * 1000, client: "claude-code", tool: "list_access", action: "read", area: null, target: "", production: false, detail: "", outcome: "done", error: null, elapsedMs: 12, ...patch });

export function mcpMock({ params, emit, fail }: Context) {
  let config: McpConfig = {
    port: 47613, approval: "always", newDashboards: false, localFolder: null, autoStart: false, keepUnlocked: false,
    grants: params.has("agents") ? { hosts: { "h-web1": "write", "h-db1": "read" }, credentials: {} } : {},
  };
  let running = params.has("agents");
  let token = "Zk3v9QmX1tB7yRw5LcN8dHs2FgJ4aPeU6oTiKqWxYz0";
  let pending: McpRequest[] = [];
  let log: McpActivity[] = params.has("agents")
    ? [
        line(9, 4, { tool: "run_command", action: "command", area: "hosts", target: "web-01", production: true, detail: "systemctl restart php8.3-fpm", outcome: "denied", error: "the user did not allow this change", elapsedMs: 8200 }),
        line(8, 21, { tool: "execute_sql", action: "execute", area: "databases", target: "shop", detail: "UPDATE orders SET status = 'paid' WHERE id = 4182", elapsedMs: 38 }),
        line(7, 40, { tool: "query_database", action: "query", area: "databases", target: "shop", detail: "SELECT id, status, total FROM orders WHERE created_at > now() - interval 1 day", elapsedMs: 64 }),
        line(6, 66, { tool: "search_logs", action: "search", area: "sources", target: "New Relic", production: true, detail: "service: middleware-core · text: /login · minutes: 60", elapsedMs: 1840 }),
        line(5, 70, { tool: "read_file", action: "fileRead", area: "hosts", target: "web-01", production: true, detail: "/var/www/shop/config/app.php", elapsedMs: 210 }),
        line(4, 75, { tool: "write_note", action: "write", area: "notes", target: "Work", detail: "incidents/2026-12-25 login" }),
        line(3, 90, { tool: "read_credential", action: "secret", area: "credentials", target: "Stripe" }),
        line(2, 95, { tool: "send_api_request", action: "send", area: "apis", target: "Shop API", detail: "Login · POST {{base}}/login", outcome: "failed", error: "connection refused", elapsedMs: 2030 }),
        line(1, 100, {}),
      ]
    : [];
  const changed = () => emit("mcp:changed", null);
  const record = (item: McpActivity) => {
    log = [item, ...log.filter((a) => a.id !== item.id)];
    emit("mcp:activity", item);
  };
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const commands: Record<string, (a: any) => unknown> = {
    mcp_status: () => ({ running, port: config.port, program: "C:\\Program Files\\Hostdeck\\hostdeck.exe", args: ["--mcp"], pending: [...pending] }),
    mcp_config_get: () => structuredClone(config),
    mcp_config_set: ({ value }: { value: McpConfig }) => void (config = JSON.parse(JSON.stringify(value)) as McpConfig),
    mcp_start: () => {
      if (params.has("agentsPort")) fail("conflict", "could not use the port", String(config.port));
      running = true;
      changed();
    },
    mcp_stop: () => {
      running = false;
      pending = [];
      changed();
    },
    mcp_token: ({ reset }: { reset: boolean }) => (reset ? (token = `n${token.slice(1)}`) : token),
    mcp_activity: () => [...log],
    mcp_activity_clear: () => void (log = log.filter((a) => a.outcome === "running" || a.outcome === "waiting")),
    mcp_answer: ({ id, answer }: { id: string; answer: McpAnswer }) => {
      const found = log.find((a) => a.id === id);
      pending = pending.filter((p) => p.id !== id);
      if (found) record({ ...found, outcome: answer === "deny" ? "denied" : "done", elapsedMs: 900 });
      changed();
    },
  };
  return {
    /** For the tests: what an agent would do. */
    ask(request: Partial<McpRequest>) {
      const full: McpRequest = { id: `r${Math.random()}`, client: "claude-code", tool: "run_command", action: "command", area: "hosts", target: "web-01", production: true, detail: "systemctl restart php8.3-fpm", destructive: false, ...request };
      pending.push(full);
      record({ ...line(0, 0, {}), ...full, at: Date.now(), outcome: "waiting", error: null, elapsedMs: 0 });
      changed();
    },
    record,
    commands,
  };
}
