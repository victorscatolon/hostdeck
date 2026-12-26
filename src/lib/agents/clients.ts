/** How to add the server to each program. Checked in the documentation of each one in December 2026. */
import type { McpStatus } from "@/ipc/bindings/McpStatus";

export type System = "windows" | "macos" | "linux";
export type StepText =
  | "terminal" | "openFile" | "paste" | "claudeDesktop" | "claudeDesktopRestart" | "claudeCodeCheck" | "codexCheck" | "codexShared" | "webWhy" | "webCreate"
  | "webInit" | "webRun" | "webAdd" | "cursorCheck" | "antigravityCheck" | "opencodeCheck" | "vscodeCheck" | "restart" | "other";
export interface Step {
  text: StepText;
  code?: string;
  /** The code goes into a file that may already have other servers. */
  merge?: boolean;
  links?: { label: "docs" | "tunnels"; url: string }[];
}
export interface Client {
  id: string;
  /** Without a name, the text is `agents.install.<id>`. */
  name?: string;
  steps: Step[];
}

export function systemOf(userAgent: string): System {
  if (/Windows/i.test(userAgent)) return "windows";
  return /Mac OS|Macintosh/i.test(userAgent) ? "macos" : "linux";
}

/** One word of a command line. Double quotes work in cmd, PowerShell and POSIX shells for a path. */
const word = (text: string, system: System) => {
  if (/^[\w./:=-]+$/.test(text)) return text;
  return system === "windows" ? `"${text}"` : `'${text.replaceAll("'", "'\\''")}'`;
};
const json = (value: unknown) => JSON.stringify(value, null, 2);
/** A literal string of TOML has no escapes, so a Windows path stays readable. */
const toml = (text: string) => (text.includes("'") ? JSON.stringify(text) : `'${text}'`);

export function clientsFor({ program, args }: Pick<McpStatus, "program" | "args">, system: System): Client[] {
  const line = [program, ...args].map((p) => word(p, system)).join(" ");
  const servers = json({ mcpServers: { portopus: { command: program, args } } });
  const home = (path: string) => (system === "windows" ? `%USERPROFILE%\\${path.replaceAll("/", "\\")}` : `~/${path}`);
  const config = { windows: "%APPDATA%\\Claude\\claude_desktop_config.json", macos: "~/Library/Application Support/Claude/claude_desktop_config.json", linux: "~/.config/Claude/claude_desktop_config.json" };
  const devin = system === "windows" ? "%APPDATA%\\devin\\mcp_config.json" : "~/.config/devin/mcp_config.json";
  const file = (path: string, code: string): Step[] => [{ text: "openFile", code: path }, { text: "paste", code, merge: true }];
  // Whoever uses it answers a question on the screen, which takes longer than the usual limit of a tool.
  const codex = `[mcp_servers.portopus]\ncommand = ${toml(program)}\nargs = [${args.map(toml).join(", ")}]\ntool_timeout_sec = 600`;
  const tunnel = system === "windows" ? `"${line.replaceAll('"', '\\"')}"` : word(line, system);
  return [
    { id: "claude", name: "Claude", steps: [{ text: "claudeDesktop", code: config[system] }, { text: "paste", code: servers, merge: true }, { text: "claudeDesktopRestart" }] },
    { id: "claudeCode", name: "Claude Code", steps: [{ text: "terminal", code: `claude mcp add --scope user --transport stdio portopus -- ${line}` }, { text: "claudeCodeCheck" }] },
    { id: "chatgpt", name: "ChatGPT / Codex", steps: [{ text: "codexShared", code: `codex mcp add portopus -- ${line}` }, ...file(home(".codex/config.toml"), codex), { text: "codexCheck" }] },
    {
      id: "web",
      steps: [
        { text: "webWhy" },
        { text: "webCreate", links: [{ label: "tunnels", url: "https://platform.openai.com/settings/organization/tunnels" }, { label: "docs", url: "https://developers.openai.com/api/docs/guides/secure-mcp-tunnels" }] },
        { text: "webInit", code: `tunnel-client init --sample sample_mcp_stdio_local --profile portopus --tunnel-id tunnel_ID --mcp-command ${tunnel}` },
        { text: "webRun", code: "tunnel-client run --profile portopus" },
        { text: "webAdd" },
      ],
    },
    { id: "cursor", name: "Cursor", steps: [...file(home(".cursor/mcp.json"), servers), { text: "cursorCheck" }] },
    { id: "antigravity", name: "Antigravity", steps: [...file(home(".gemini/config/mcp_config.json"), servers), { text: "antigravityCheck" }] },
    { id: "opencode", name: "OpenCode", steps: [...file(home(".config/opencode/opencode.json"), json({ mcp: { servers: { portopus: { type: "local", command: [program, ...args] } } } })), { text: "opencodeCheck" }] },
    { id: "vscode", name: "VS Code (Copilot)", steps: [...file(home(".copilot/mcp-config.json"), json({ mcpServers: { portopus: { type: "stdio", command: program, args, tools: ["*"] } } })), { text: "vscodeCheck" }] },
    { id: "gemini", name: "Gemini CLI", steps: [...file(home(".gemini/settings.json"), servers), { text: "restart" }] },
    { id: "devin", name: "Windsurf / Devin", steps: [...file(devin, servers), { text: "restart" }] },
    { id: "other", steps: [{ text: "other", code: servers, merge: true }] },
  ];
}
