/** Core simulator to see the UI in the browser. Never goes into the production bundle. */
import type { Completion } from "@/ipc/bindings/Completion";
import type { LocalShell } from "@/ipc/bindings/LocalShell";
import type { ActiveForward } from "@/ipc/bindings/ActiveForward";
import type { AppError } from "@/ipc/bindings/AppError";
import type { CommandHistoryItem } from "@/ipc/bindings/CommandHistoryItem";
import type { ConnectionInfo } from "@/ipc/bindings/ConnectionInfo";
import type { Danger } from "@/ipc/bindings/Danger";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import type { DbNode } from "@/ipc/bindings/DbNode";
import type { DbNodeKind } from "@/ipc/bindings/DbNodeKind";
import type { ErrorCode } from "@/ipc/bindings/ErrorCode";
import type { FileEntry } from "@/ipc/bindings/FileEntry";
import type { FileRef } from "@/ipc/bindings/FileRef";
import type { FolderChange } from "@/ipc/bindings/FolderChange";
import type { Forward } from "@/ipc/bindings/Forward";
import type { ImportEntry } from "@/ipc/bindings/ImportEntry";
import type { Preferences } from "@/ipc/bindings/Preferences";
import type { QueryEvent } from "@/ipc/bindings/QueryEvent";
import type { QueryHistoryItem } from "@/ipc/bindings/QueryHistoryItem";
import type { RowEdit } from "@/ipc/bindings/RowEdit";
import type { SnippetCall } from "@/ipc/bindings/SnippetCall";
import type { SyncStatus } from "@/ipc/bindings/SyncStatus";
import type { TransferInfo } from "@/ipc/bindings/TransferInfo";
import type { TransferRequest } from "@/ipc/bindings/TransferRequest";
import type { VaultStatus } from "@/ipc/bindings/VaultStatus";
import type { EditableKind, HistoryScope, TerminalClip, TerminalSource } from "@/ipc/commands";
import { defaultPreferences, newDesktop } from "@/lib/defaults";
import { baseName, dirName } from "@/lib/paths";
import { fillSnippet } from "@/lib/snippet";
import { ABSENT_SECRETS, entities, LOCAL_HOME, now, ORDERS, order, REMOTE_HOME, TEXTS, tree } from "./data";
import { childrenOf, resultOf, statementAt, statementsOf, VERSIONS } from "./engines";
import { apiMock } from "./api";
import { boardsMock } from "./boards";
import { containersMock } from "./containers";
import { desktopMock } from "./desktop";
import { mcpMock } from "./mcp";
import { notesMock } from "./notes";
import { forgeMock } from "./forge";
import { observeMock } from "./observe";

/* eslint-disable @typescript-eslint/no-explicit-any, @typescript-eslint/only-throw-error, @typescript-eslint/no-unsafe-return, @typescript-eslint/no-unsafe-call, @typescript-eslint/restrict-plus-operands, no-control-regex, @typescript-eslint/no-unsafe-argument, @typescript-eslint/no-unsafe-assignment, @typescript-eslint/no-unsafe-member-access */
type Args = Record<string, any>;
interface MockWindow {
  __TAURI_INTERNALS__: unknown;
  __TAURI_EVENT_PLUGIN_INTERNALS__: unknown;
  __mock: { calls: string[]; emit: (event: string, payload: unknown) => void; copyFiles: (paths: string[]) => void; args: (cmd: string) => Args[]; notes: unknown; api: unknown; desktop: unknown; containers: unknown; mcp: unknown };
}

const fail = (code: ErrorCode, message = "", detail: string | null = null): never => {
  throw { code, message, detail } satisfies AppError;
};
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

export function install() {
  const params = new URLSearchParams(location.search);
  const ids = () => Math.random().toString(36).slice(2, 10);
  const callbacks = new Map<number, (data: unknown) => void>();
  const listeners = new Map<number, { event: string; handler: number }>();
  const calls: { cmd: string; args: Args }[] = [];
  let nextCallback = 1;

  const emit = (event: string, payload: unknown) => {
    for (const [id, l] of listeners) if (l.event === event) callbacks.get(l.handler)?.({ event, id, payload });
  };
  /** Reproduces the `Channel` protocol: numbered messages. */
  const sender = <T>(channel: { id: number }) => {
    let index = 0;
    return (message: T) => callbacks.get(channel.id)?.({ index: index++, message });
  };

  const db = entities(params.has("empty"));
  const vault: VaultStatus = { state: (params.get("state") as VaultStatus["state"] | null) ?? "unlocked", keychainAvailable: true, keychainEnabled: true };
  let prefs: Preferences = { ...defaultPreferences(), theme: params.get("theme") ?? "dark", locale: params.get("locale") ?? "en", gpuAcceleration: !params.has("nogpu") };
  let keymap: Record<string, string> = {};
  const connections = new Map<string, ConnectionInfo>();
  if (!params.has("empty")) for (const [id, latencyMs] of [["h-web1", 24], ["h-db1", 27], ["h-bastion", 18]] as const) connections.set(id, { hostId: id, state: { state: "connected" }, latencyMs });
  const connect = async (hostId: string) => {
    if (connections.get(hostId)?.state.state === "connected") return;
    const set = (info: ConnectionInfo) => (connections.set(hostId, info), emit("ssh:connection", info));
    set({ hostId, state: { state: "connecting" }, latencyMs: null });
    await wait(250);
    const host = db.host.find((h) => h.id === hostId);
    if (hostId === "h-git") {
      set({ hostId, state: { state: "disconnected", reason: "host key changed" }, latencyMs: null });
      fail("hostKeyChanged", `the server key of ${host?.address}:22 does not match the saved one`, "expected ssh-ed25519 SHA256:mVx8Zq1n0R4kM2dGf7TtYpWc5aLsJb9eHoUi3NQvXyE\nreceived ssh-ed25519 SHA256:Qk7rT0bPz5LwCj2nXvEy9uHs4dFgMa8iKo1RtVcB6eY");
    }
    set({ hostId, state: { state: "connected" }, latencyMs: 12 + Math.floor(Math.random() * 30) });
  };
  const touchRef = async (r: FileRef) => r.side.type === "remote" && (await connect(r.side.hostId));

  // Files
  const local = tree(false);
  const remote = tree(true);
  const fs = (r: FileRef) => (r.side.type === "local" ? local : remote);
  const siblings = (r: FileRef) => fs(r).get(dirName(r.path)) ?? fail("notFound", r.path);
  const texts = { ...TEXTS };
  const version = (content: string) => ({ size: content.length, modified: now, sha256: `${content.length}:${content.slice(0, 40)}` });
  const textOf = (r: FileRef) => (texts[baseName(r.path)] ??= `# ${baseName(r.path)}\n`);

  // Transfers
  const transfers = new Map<string, TransferInfo>();
  let pushTransfers: ((items: TransferInfo[]) => void) | undefined;
  let ticking: ReturnType<typeof setInterval> | undefined;
  const make = (r: Pick<TransferRequest, "source" | "target">, patch: Partial<TransferInfo> = {}): TransferInfo => {
    const size = fs(r.source).get(dirName(r.source.path))?.find((e) => e.path === r.source.path)?.size ?? 1_000_000;
    return { id: ids(), source: r.source, target: r.target, state: "queued", totalBytes: Math.max(size, 1), doneBytes: 0, totalFiles: 1, doneFiles: 0, currentFile: null, bytesPerSecond: 0, etaSeconds: null, error: null, ...patch };
  };
  const put = (t: TransferInfo) => (transfers.set(t.id, t), pushTransfers?.([t]));
  const finish = (t: TransferInfo) => {
    const at = siblings(t.target);
    const name = baseName(t.target.path);
    if (!at.some((e) => e.name === name)) at.push({ name, path: t.target.path, kind: "file", targetIsDir: false, size: t.totalBytes, modified: Date.now(), mode: 0o644, owner: "deploy", group: "deploy", hidden: name.startsWith(".") });
    put({ ...t, state: "done", doneBytes: t.totalBytes, doneFiles: 1, bytesPerSecond: 0, etaSeconds: null });
  };
  const tick = () => {
    const running = [...transfers.values()].filter((t) => t.state === "running" || t.state === "queued");
    if (!running.length) {
      clearInterval(ticking);
      ticking = undefined;
      return;
    }
    for (const t of running) {
      const doneBytes = Math.min(t.totalBytes, t.doneBytes + 2_600_000);
      if (doneBytes >= t.totalBytes) finish(t);
      else put({ ...t, state: "running", doneBytes, bytesPerSecond: 13_000_000, etaSeconds: Math.ceil((t.totalBytes - doneBytes) / 13_000_000) });
    }
  };
  const startTicking = () => (ticking ??= setInterval(tick, 200));

  // Terminal
  let session: unknown = null;
  let sentCommands: CommandHistoryItem[] = ["docker compose ps", "tail -f storage/logs/app.log", "git pull --ff-only", "df -h", "journalctl -u nginx --since today"].map((command, i) => ({ id: `c-${i}`, hostId: i === 3 ? null : "h-web1", command, executedAt: now - i * 3_700_000 }));
  const inScope = (c: CommandHistoryItem, scope: HistoryScope) => scope.type === "all" || c.hostId === (scope.type === "host" ? scope.hostId : null);
  const terminals = new Map<string, { send: (m: unknown) => void; line: string; prompt: string; sent: number; acked: number; shell: LocalShell | null }>();
  const serialPorts = new Map<string, string>();
  const encoder = new TextEncoder();
  const say = (id: string, text: string) => {
    const term = terminals.get(id);
    if (!term) return;
    const bytes = encoder.encode(text);
    term.sent += bytes.byteLength;
    term.send(bytes.buffer);
  };
  const SHELLS: LocalShell[] = [
    { id: "powershell", name: "Windows PowerShell", kind: "powerShell", program: "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe", distro: null },
    { id: "gitbash", name: "Git Bash", kind: "bash", program: "C:\\Program Files\\Git\\bin\\bash.exe", distro: null },
    { id: "cmd", name: "Command Prompt", kind: "cmd", program: "C:\\Windows\\System32\\cmd.exe", distro: null },
    { id: "wsl:Ubuntu", name: "Ubuntu", kind: "wsl", program: "C:\\Windows\\System32\\wsl.exe", distro: "Ubuntu" },
  ];
  /** The marks of the scripts in `crates/ssh/src/shells`. */
  const mark = (kind: string) => `\x1b]633;m;${kind}\x07`;
  const LOCAL_DIR = "C:\\Users\\alex\\portopus";
  const G = "\x1b[32m", B = "\x1b[34m", Y = "\x1b[33m", R = "\x1b[31m", D = "\x1b[90m", X = "\x1b[0m";
  const runShell = (id: string, line: string) => {
    if (line === "exit") return terminals.get(id)?.send({ type: "exit", code: 0 });
    if (line.startsWith("fail")) say(id, `${R}error${X}: 2 tests failed\r\n  src/lib/blocks.ts:42:7\r\n`);
    else if (line.startsWith("flood")) for (let i = 0; i < 400; i++) say(id, `${D}${i}${X} ${"abcdefghij".repeat(9)}\r\n`);
    // Like the coding agents: from here on, a paste comes marked.
    else if (line === "agent") say(id, "\x1b[?2004h");
    else if (line === "ls") say(id, `${B}app${X}  ${B}bootstrap${X}  ${B}public${X}  ${B}storage${X}  artisan  composer.json  nginx.conf\r\n`);
    else if (line === "systemctl status nginx") {
      say(id, `${G}●${X} nginx.service - A high performance web server and a reverse proxy server\r\n     Loaded: loaded (/lib/systemd/system/nginx.service; ${G}enabled${X})\r\n     Active: ${G}active (running)${X} since Mon 2026-11-16 03:12:44 UTC; 2 days ago\r\n   Main PID: 812 (nginx)\r\n      Tasks: 9 (limit: 9421)\r\n     Memory: 41.7M\r\n`);
      say(id, `\r\n${D}Nov 18 14:31:02${X} web-01 nginx[812]: ${Y}[warn]${X} upstream response is buffered to a temporary file\r\n${D}Nov 18 14:31:40${X} web-01 nginx[812]: ${R}[error]${X} connect() failed (111: Connection refused) while connecting to upstream\r\n${D}docs: https://nginx.org/en/docs/${X}\r\n`);
    } else if (line) say(id, `${line.split(" ")[0]}: command not found\r\n`);
  };

  // Databases
  interface Query { send: (e: QueryEvent) => void; sql: string; at: number; total: number; size: number; index: number }
  const queries = new Map<string, Query>();
  const sessions = new Map<string, DbConnection>();
  const history: QueryHistoryItem[] = [];
  const totalFor = (sql: string) => (/\bevents\b/i.test(sql) ? 100_000 : /limit\s+(\d+)/i.exec(sql) ? Number(/limit\s+(\d+)/i.exec(sql)![1]) : 1_842);
  const page = (id: string) => {
    const q = queries.get(id);
    if (!q) return;
    const end = Math.min(q.total, q.at + q.size);
    while (q.at < end) {
      const to = Math.min(end, q.at + 2000);
      q.send({ type: "rows", index: q.index, rows: Array.from({ length: to - q.at }, (_, i) => order(q.at + i)) });
      q.at = to;
    }
    if (q.at < q.total) q.send({ type: "pageEnd", index: q.index });
    else {
      q.send({ type: "statementDone", index: q.index, rowsAffected: 0, rowsReturned: q.total, elapsedMs: 38 });
      q.send({ type: "finished" });
      queries.delete(id);
    }
  };
  const quote = (v: string | null) => (v === null ? "NULL" : `'${v.replaceAll("'", "''")}'`);
  const node = (path: string[], kind: DbNodeKind, hasChildren = true, detail: string | null = null): DbNode => ({ path, name: path.at(-1)!, kind, detail, hasChildren });
  const driverOf = (a: Args) => sessions.get(a.sessionId)?.driver ?? "postgres";
  const children = (path: string[]): DbNode[] => {
    const at = path.at(-1);
    if (!path.length) return [node(["public"], "schema"), node(["audit"], "schema")];
    if (path.length === 1) return [node([...path, "tables"], "tableFolder"), node([...path, "views"], "viewFolder"), node([...path, "routines"], "routineFolder")];
    if (at === "tables") return ["customers", "coupons", "addresses", "stock", "events", "order_items", "payments", "orders", "products"].map((n) => node([...path, n], "table"));
    if (at === "views") return [node([...path, "sales_per_day"], "view")];
    if (at === "routines") return [node([...path, "recalculate_stock"], "routine", false, "(product_id int8)")];
    if (at === "columns") return ORDERS.map((c) => node([...path, c.name], "column", false, c.dbType));
    if (at === "indexes") return [node([...path, "orders_pkey"], "index", false, "id"), node([...path, "orders_status_idx"], "index", false, "status")];
    if (at === "keys") return [node([...path, "orders_pkey"], "key", false, "PRIMARY KEY (id)")];
    return [node([...path, "columns"], "columnFolder"), node([...path, "indexes"], "indexFolder"), node([...path, "keys"], "keyFolder")];
  };
  const dangersOf = (sql: string): Danger[] =>
    sql.split(";").map((s) => s.trim()).filter(Boolean).flatMap((statement): Danger[] => {
      if (/^drop\b/i.test(statement)) return [{ kind: "drop", statement, confirm: statement.split(/\s+/)[2] ?? "DROP" }];
      if (/^truncate\b/i.test(statement)) return [{ kind: "truncate", statement, confirm: statement.split(/\s+/).at(-1)! }];
      if (/^(update|delete)\b/i.test(statement) && !/\bwhere\b/i.test(statement)) return [{ kind: /^update/i.test(statement) ? "updateWithoutWhere" : "deleteWithoutWhere", statement, confirm: /^(?:update|delete\s+from)\s+(\S+)/i.exec(statement)?.[1] ?? "" }];
      return [];
    });

  // Tunnels and sync
  let forwards: ActiveForward[] = params.has("empty") ? [] : [
    { id: "f-1", hostId: "h-mon", name: "Grafana", kind: "local", bindAddress: "127.0.0.1", bindPort: 3000, target: "127.0.0.1:3000", connections: 2, bytesIn: 18_422_001, bytesOut: 402_113, error: null },
    { id: "auto-1", hostId: "h-db1", name: "shop (primary)", kind: "local", bindAddress: "127.0.0.1", bindPort: 51_882, target: "localhost:5432", connections: 1, bytesIn: 882_104, bytesOut: 22_410, error: null },
  ];
  let sync: SyncStatus = params.has("empty") ? { phase: { state: "off" }, provider: null, lastSync: null, pendingOps: 0, includeSecrets: false } : { phase: { state: "idle" }, provider: "Cloudflare R2, bucket portopus-sync", lastSync: now - 180_000, pendingOps: 0, includeSecrets: false };
  const setSync = (patch: Partial<SyncStatus>) => emit("sync:status", (sync = { ...sync, ...patch }));
  let conflicts = [
    { id: "c-1", kind: "host", entityId: "h-hml", entityName: "shop-staging", field: "address", losingValue: "10.21.0.8", winningValue: "staging.shop.example.com", losingDevice: "Alex's MacBook", detectedAt: now - 7_200_000 },
    { id: "c-2", kind: "snippet", entityId: "sn-2", entityName: "Disk usage", field: "body", losingValue: "df -hT {{path:/}}", winningValue: "df -h {{path:/}}", losingDevice: "Alex's MacBook", detectedAt: now - 9_000_000 },
  ];
  const cancelled = new Set<string>();
  const job = async (a: Args, unit: string, total: number) => {
    const send = sender<unknown>(a.channel);
    for (let i = 1; i <= 10; i++) {
      if (cancelled.has(a.opId)) fail("cancelled");
      send({ done: (total / 10) * i, total, unit });
      await wait(120);
    }
  };
  const notes = notesMock({ emit, fail, job, cancelled: (opId) => cancelled.has(opId), locked: () => vault.state === "locked" });
  const api = apiMock({ emit, fail, sender, cancelled: (opId) => cancelled.has(opId), locked: () => vault.state === "locked", history: () => prefs.apiHistory, connect });
  const forge = forgeMock(fail);
  const observe = observeMock({ fail, connected: (hostId) => connections.get(hostId)?.state.state === "connected", connect, entities: () => db });
  const boards = boardsMock({ fail }) as Record<string, (args: Args) => unknown>;
  const desktop = desktopMock({ fail, sender, cancelled: (opId) => cancelled.has(opId), desktops: () => db.remoteDesktop });
  const containers = containersMock({ params, emit, fail, wait, sender, connect, isCancelled: (opId) => cancelled.has(opId), production: (hostId) => db.host.find((h) => h.id === hostId)?.environment === "production" });
  const mcp = mcpMock({ params, emit, fail });
  const save = (kind: EditableKind, value: any) => {
    // As JSON, like the real IPC: forms send reactive objects, which cannot be cloned.
    const saved = { ...JSON.parse(JSON.stringify(value)), id: value.id || ids() };
    const list = db[kind] as { id: string }[];
    const at = list.findIndex((x) => x.id === saved.id);
    if (at >= 0) list[at] = saved;
    else list.push(saved);
    return structuredClone(saved);
  };

  const absent = new Set(ABSENT_SECRETS);
  const typed = new Map<string, string>();
  const secret = (id: string): string => (absent.has(id) ? fail("notFound", "not found: secret") : (typed.get(id) ?? "example-secret"));
  /** Not a real code: it only changes with the period, like one. */
  const totp = (id: string) => {
    secret(id);
    const secs = Math.floor(Date.now() / 1000);
    const seed = Array.from(id).reduce((n, ch) => (n * 31 + ch.charCodeAt(0)) % 1_000_003, Math.floor(secs / 30) % 1_000_003);
    return { code: String((seed * 7919) % 1_000_000).padStart(6, "0"), periodSecs: 30, remainingSecs: 30 - (secs % 30) };
  };

  const commands: Record<string, (a: Args) => unknown> = {
    vault_status: () => ({ ...vault }),
    vault_create: () => ((vault.state = "unlocked"), "K7QF-2M9D-XR4T-W8HB-5NCJ-6PZE-3VYA-9SGU"),
    vault_recover: () => ((vault.state = "unlocked"), "B3XN-8TQE-5HRK-2WVD-7MFA-4CJY-6PSZ-9UGL"),
    vault_unlock: async (a) => {
      await wait(200);
      if (a.password === "wrong") fail("wrongPassword");
      vault.state = "unlocked";
    },
    vault_unlock_keychain: () => void (vault.state = "unlocked"),
    vault_lock: () => void (vault.state = "locked"),
    vault_change_password: (a) => a.current === "wrong" && fail("wrongPassword"),
    vault_set_keychain: (a) => void (vault.keychainEnabled = a.enabled),
    vault_touch: () => undefined,
    entity_list: (a) => structuredClone(db[a.kind as EditableKind]),
    entity_save: (a) => save(a.kind, a.value),
    entity_delete: (a) => void ((db as Args)[a.kind] = (db as Args)[a.kind].filter((x: { id: string }) => x.id !== a.id)),
    secret_set: (a) => {
      const id: string = a.id ?? `s-${ids()}`;
      absent.delete(id);
      typed.set(id, a.value);
      return id;
    },
    secret_reveal: (a) => secret(a.id),
    secret_copy: (a) => void secret(a.id),
    secret_delete: (a) => (secret(a.id), void absent.add(a.id)),
    credential_totp: (a) => totp(a.secretId),
    credential_totp_copy: (a) => void totp(a.secretId),
    credential_totp_check: (a) => !/^(otpauth:\/\/totp[/?].*secret=[a-z2-7]+|[a-z2-7\s-]{8,}=*$)/i.test(a.value) && fail("invalidInput", "not a valid one-time code key"),
    password_generate: (a) => {
      const all = [a.options.lowercase && "abcdefghijklmnopqrstuvwxyz", a.options.uppercase && "ABCDEFGHIJKLMNOPQRSTUVWXYZ", a.options.digits && "0123456789", a.options.symbols && "!#$%&*+-.:;=?@^_~|"].filter(Boolean).join("");
      const chars = a.options.avoidAmbiguous ? all.replace(/[Il1|O0o]/g, "") : all;
      return Array.from({ length: a.options.length }, () => chars[Math.floor(Math.random() * chars.length)]).join("");
    },
    preferences_get: () => ({ ...prefs }),
    preferences_set: (a) => void (prefs = a.value),
    notification_show: () => undefined,
    keymap_get: () => ({ ...keymap }),
    keymap_set: (a) => void (keymap = a.value),

    ssh_config_preview: async () => (await wait(150), [
      { alias: "bastion", hostName: "bastion.example.com", port: 22, user: "alex", identityFile: "~/.ssh/id_ed25519", proxyJump: [], ignored: [] },
      { alias: "queue-01", hostName: "10.20.0.31", port: 22, user: "deploy", identityFile: "~/.ssh/deploy", proxyJump: ["bastion"], ignored: ["ControlMaster", "ControlPath"] },
      { alias: "cache-01", hostName: "10.20.0.41", port: 2200, user: "deploy", identityFile: null, proxyJump: ["bastion"], ignored: [] },
    ]),
    ssh_config_import: (a) => a.aliases.map((alias: string) => save("host", { ...db.host[0], id: "", name: alias, address: `${alias}.example.com`, groupId: null, identityId: null, environment: "none", favorite: false })),
    import_preview: async (a) => {
      await wait(150);
      if (params.has("noimport") && !a.path) fail("notFound", "not found: data-sources.json");
      const entry = (e: Partial<ImportEntry> & Pick<ImportEntry, "id" | "name" | "target">): ImportEntry => ({ folder: null, via: [], password: "saved", unsupported: null, ignored: [], exists: false, ...e });
      if (["dotenv", "bitwarden", "onepassword"].includes(a.source)) {
        if (!a.path) fail("notFound", "not found: import file");
        if (a.source === "bitwarden" && a.password !== "demo") fail("wrongPassword", "the export needs its password");
        return a.source === "dotenv"
          ? { path: a.path, plainText: true, entries: [
              entry({ id: "STRIPE_API_KEY", name: "STRIPE_API_KEY", target: "" }),
              entry({ id: "DB_PASSWORD", name: "DB_PASSWORD", target: "", exists: !!a.groupId }),
              entry({ id: "MOTD", name: "MOTD", target: "", unsupported: "unclosedQuotes" }),
            ] }
          : { path: a.path, plainText: a.source === "onepassword", entries: [
              entry({ id: "c1", name: "Registrar", folder: "Clients / Shop", target: "alex · registrar.example.com", ignored: ["passwordHistory", "passkeys"] }),
              entry({ id: "c2", name: "Mail API", folder: "Clients / Shop", target: "api.example.com" }),
              entry({ id: "c3", name: "Contract", target: "", password: "none", unsupported: "document", ignored: ["attachments"] }),
            ] };
      }
      return a.source === "winscp"
        ? { path: a.path ?? "C:\\Users\\alex\\AppData\\Roaming\\WinSCP.ini", plainText: false, entries: [
            entry({ id: "w1", name: "shop-web", folder: "Clients / Shop", target: "deploy@203.0.113.10:22" }),
            entry({ id: "w2", name: "shop-internal", folder: "Clients / Shop", target: "root@10.0.0.5:22", via: ["deploy@203.0.113.10:22"], ignored: ["Proxy"] }),
            entry({ id: "w3", name: "old-site", target: "ftp://site@ftp.example.com:21", password: "saved" }),
            entry({ id: "w5", name: "cloud-backup", target: "key@s3.example.com:443", unsupported: "S3" }),
            entry({ id: "w4", name: "web-01", target: "deploy@web-01:22", exists: true }),
          ] }
        : { path: a.path ?? "C:\\Users\\alex\\AppData\\Roaming\\DBeaverData", plainText: false, entries: [
            entry({ id: "d1", name: "reports", folder: "Clients", target: "readonly@db.example.com:5432/reports" }),
            entry({ id: "d2", name: "legacy", target: "root@localhost:3306", via: ["bob@gw.example.com:22"], password: "unreadable" }),
            entry({ id: "d3", name: "erp", target: "erp@10.0.0.9:50000", unsupported: "db2" }),
          ] };
    },
    import_run: (a) => {
      if (["dotenv", "bitwarden", "onepassword"].includes(a.source)) {
        for (const id of a.ids) save("credential", { ...db.credential[0], id: "", name: a.source === "dotenv" ? id : `imported-${id}`, groupId: a.groupId, favorite: false });
        return { hosts: 0, databases: 0, credentials: a.ids.length };
      }
      for (const id of a.ids) {
        if (a.source === "winscp") save("host", { ...db.host[0], id: "", name: `imported-${id}`, groupId: null, identityId: null, favorite: false });
        else save("dbConnection", { ...db.dbConnection[0], id: "", name: `imported-${id}`, hostId: null, favorite: false });
      }
      return a.source === "winscp" ? { hosts: a.ids.length, databases: 0, credentials: 0 } : { hosts: 0, databases: a.ids.length, credentials: 0 };
    },
    ssh_connections: () => [...connections.values()],
    ssh_disconnect: (a) => {
      const info: ConnectionInfo = { hostId: a.hostId, state: { state: "disconnected", reason: null }, latencyMs: null };
      connections.set(a.hostId, info);
      emit("ssh:connection", info);
    },
    ssh_answer_host_key: () => undefined,
    ssh_answer_prompt: () => undefined,
    ssh_forget_host_key: () => undefined,

    terminal_open: async (a) => {
      const source = a.source as TerminalSource;
      if (source.type === "ssh") await connect(source.hostId);
      const host = source.type === "ssh" ? db.host.find((h) => h.id === source.hostId) : undefined;
      const saved = source.type === "connection" ? (db.terminalConnection.find((c) => c.id === source.connectionId) ?? fail("notFound")) : undefined;
      if (saved?.hostId) await connect(saved.hostId);
      if (saved?.kind === "serial" && !serialPorts.has(saved.id)) fail("notFound", "no serial port was chosen on this computer");
      const id = ids();
      const cwd = source.type === "local" ? (source.cwd ?? LOCAL_DIR) : LOCAL_DIR;
      const shell = source.type === "local" ? (SHELLS.find((x) => x.id === (prefs.terminalProfiles.find((x) => x.id === source.profile)?.shell ?? source.profile)) ?? SHELLS[0]) : null;
      if (source.type === "container") {
        await containers.enter(source.source, source.containerId);
        terminals.set(id, { send: sender(a.channel), line: "", prompt: `${source.containerId.slice(0, 12)}:/app# `, sent: 0, acked: 0, shell });
        say(id, `${source.containerId.slice(0, 12)}:/app# `);
        return { id, shell, mark: null };
      }
      const prompt = host ? `${G}${host.username}@${host.name}${X}:${B}~/app${X}$ ` : saved ? `${saved.name.replaceAll(" ", "-")}> ` : `${mark(`cwd;${cwd}`)}${mark("A")}${B}PS ${cwd}>${X} ${mark("B")}`;
      terminals.set(id, { send: sender(a.channel), line: "", prompt, sent: 0, acked: 0, shell });
      say(id, host ? `Last login: Wed Nov 18 14:02:11 2026 from 10.8.0.4\r\n${prompt}` : saved?.kind === "telnet" ? `\r\nUser Access Verification\r\n\r\n${prompt}` : prompt);
      return { id, shell, mark: shell && "m" };
    },
    terminal_write: (a) => {
      const term = terminals.get(a.id);
      if (!term) return fail("notFound");
      for (const ch of (a.data as string).replace(/\x1b\[20[01]~/g, "")) {
        if (ch === "\r") {
          const { line } = term;
          term.line = "";
          say(a.id, "\r\n");
          const local = term.shell && line.trim();
          if (local) say(a.id, mark(`C;${line.replaceAll("\\", "\\\\")}`));
          const wait = Number(/^sleep (\d+)/.exec(line)?.[1] ?? 0) * 1000;
          const end = () => {
            runShell(a.id, line.trim());
            if (local && line.trim() !== "exit") say(a.id, mark(`D;${line.startsWith("fail") ? 1 : 0}`));
            if (line.trim() !== "exit") say(a.id, term.prompt);
          };
          if (wait) setTimeout(end, wait);
          else end();
        } else if (ch === "\x7f") {
          if (term.line) say(a.id, "\b \b");
          term.line = term.line.slice(0, -1);
        } else if (ch >= " ") {
          term.line += ch;
          say(a.id, ch);
        }
      }
    },
    serial_ports: () => wait(150).then(() => [{ name: "COM3", description: "USB Serial Port" }, { name: "COM7", description: null }]),
    serial_port_get: (a) => serialPorts.get(a.connectionId) ?? null,
    serial_port_set: (a) => {
      if (a.port) serialPorts.set(a.connectionId, a.port);
      else serialPorts.delete(a.connectionId);
    },
    x11_status: () => wait(150).then(() => ({ available: params.has("x11"), display: "localhost:0" })),
    desktop_read_rdp: () => ({ ...newDesktop(), name: "accounting", address: "accounting.example.com", port: 3390, username: "alex", domain: "EXAMPLE", audio: true }),
    terminal_shells: () => wait(150).then(() => SHELLS),
    terminal_branch: () => "feature/local-terminal",
    terminal_file: (a) => (/^(src|crates)\//.test(a.path) || a.path === "composer.json" ? `${LOCAL_DIR}\\${a.path.replaceAll("/", "\\")}` : null),
    terminal_complete: (a): Completion[] => {
      const all: Completion[] =
        a.wanted === "branch"
          ? ["develop", "feature/local-terminal", "main"].map((text) => ({ text, kind: "branch" }))
          : a.wanted === "command"
            ? ["node", "notepad", "npm", "npx"].map((text) => ({ text, kind: "command" }))
            : [...["crates\\", "docs\\", "my notes\\", "src\\"].map((text) => ({ text, kind: "folder" as const })), ...(a.wanted === "folder" ? [] : ["composer.json", "README.md"].map((text) => ({ text, kind: "file" as const })))];
      return all.filter((c) => c.text.toLowerCase().startsWith((a.word as string).toLowerCase()));
    },
    session_get: () => session,
    session_set: (a) => void (session = a.value),
    global_shortcut_set: (a) => (a.combo === "Mod+Alt+T" ? fail("io") : undefined),
    terminal_resize: () => undefined,
    terminal_history_add: (a) => {
      if (prefs.terminalHistory) sentCommands.unshift({ id: ids(), hostId: a.hostId, command: a.command, executedAt: Date.now() });
    },
    terminal_history: (a) => {
      const seen = new Set<string>();
      return sentCommands.filter((c) => inScope(c, a.scope) && c.command.toLowerCase().includes((a.search as string).toLowerCase()) && !seen.has(c.command) && seen.add(c.command)).slice(0, a.limit);
    },
    terminal_history_clear: (a) => void (sentCommands = sentCommands.filter((c) => !inScope(c, a.scope))),
    terminal_ack: (a) => void (terminals.get(a.id)!.acked += a.bytes),
    terminal_close: (a) => void terminals.delete(a.id),
    // The value is not shown: the simulator has none of the core's quoting.
    terminal_paste_secret: (a) => commands.terminal_write({ id: a.id, data: "••••••••" }),
    terminal_send_snippet: (a) => {
      const call = a.call as SnippetCall;
      const hidden = Object.fromEntries(Object.keys(call.credentials).map((k) => [k, "'••••••••'"]));
      return commands.terminal_write({ id: a.id, data: fillSnippet(call.body, { ...call.values, ...hidden }) + (a.submit ? "\r" : "") });
    },
    snippet_run: async (a) => {
      const send = sender<unknown>(a.channel);
      for (const hostId of a.hostIds as string[]) {
        await wait(300);
        send(hostId === "h-git" ? { hostId, exitCode: null, stdout: "", stderr: "", error: "connection refused" } : { hostId, exitCode: 0, stdout: "Filesystem      Size  Used Avail Use% Mounted on\n/dev/sda1        80G   31G   46G  41% /\n", stderr: "", error: null });
      }
    },
    forward_list: () => forwards,
    forward_start: async (a) => {
      const f = a.forward as Forward;
      await wait(300);
      const started: ActiveForward = { id: f.id, hostId: f.hostId, name: f.name, kind: f.kind, bindAddress: f.bindAddress, bindPort: f.bindPort || 49_731, target: f.kind === "dynamic" ? null : `${f.targetAddress}:${f.targetPort}`, connections: 0, bytesIn: 0, bytesOut: 0, error: null };
      forwards = [...forwards, started];
      return started;
    },
    forward_stop: (a) => void (forwards = forwards.filter((f) => f.id !== a.id)),

    file_list: async (a) => {
      const d = a.dir as FileRef;
      await touchRef(d);
      const path = d.path || (d.side.type === "local" ? LOCAL_HOME : REMOTE_HOME);
      const list = fs(d).get(path) ?? fail(path.includes("root") ? "permissionDenied" : "notFound", path);
      return { path, parent: path === "/" ? null : dirName(path), entries: structuredClone(list) };
    },
    file_create_dir: (a) => (siblings(a.target).push({ ...remote.get("/")![0], name: baseName(a.target.path), path: a.target.path, hidden: false }), void fs(a.target).set(a.target.path, [])),
    file_create: (a) => void siblings(a.target).push({ ...remote.get("/")![0], kind: "file", size: 0, mode: 0o644, name: baseName(a.target.path), path: a.target.path, hidden: false }),
    file_rename: (a) => void Object.assign(siblings(a.from).find((e) => e.path === a.from.path)!, { name: baseName(a.toPath), path: a.toPath }),
    file_delete: (a) => {
      for (const t of a.targets as FileRef[]) fs(t).set(dirName(t.path), siblings(t).filter((e) => e.path !== t.path));
    },
    file_chmod: (a) => void Object.assign(siblings(a.target).find((e) => e.path === a.target.path)!, { mode: a.mode }),
    file_search: async (a) => {
      const send = sender<FileEntry[]>(a.channel);
      for (const [dir, list] of fs(a.dir)) {
        if (!dir.startsWith(a.dir.path)) continue;
        await wait(80);
        send(list.filter((e) => e.name.includes(a.text)));
      }
    },
    file_read_text: async (a) => {
      await wait(80);
      const content = textOf(a.target);
      return { content, version: version(content) };
    },
    file_write_text: (a) => {
      if (a.expected && a.expected.sha256 !== version(textOf(a.target)).sha256) fail("remoteChanged");
      texts[baseName(a.target.path)] = a.content;
      return version(a.content);
    },
    file_edit_external: () => undefined,
    file_external_overwrite: () => undefined,
    updates_enabled: () => true,
    update_prepare: () => false,
    folder_compare: async (a): Promise<FolderChange[]> => {
      await wait(400);
      const s = fs(a.source).get(a.source.path)!.filter((e) => e.kind === "file");
      const t = fs(a.target).get(a.target.path)!.filter((e) => e.kind === "file");
      const names = [...new Set([...s, ...t].map((e) => e.name))];
      return names.flatMap((relativePath): FolderChange[] => {
        const source = s.find((e) => e.name === relativePath) ?? null;
        const target = t.find((e) => e.name === relativePath) ?? null;
        if (source && target) return source.size === target.size ? [] : [{ relativePath, action: relativePath === "composer.json" ? "conflict" : "copyToTarget", source, target }];
        if (source) return [{ relativePath, action: "copyToTarget", source, target }];
        return a.direction === "mirror" ? [] : [{ relativePath, action: a.direction === "both" ? "copyToSource" : "deleteInTarget", source, target }];
      });
    },
    folder_apply: (a) => {
      const list = (a.changes as FolderChange[]).filter((c) => c.action === "copyToTarget").map((c) => make({ source: { side: a.source.side, path: c.source!.path }, target: { side: a.target.side, path: `${a.target.path}/${c.relativePath}` } }));
      list.forEach(put);
      startTicking();
      return { transfers: list.map((t) => t.id), deleted: (a.changes as FolderChange[]).filter((c) => c.action === "deleteInTarget").length, kept: [] };
    },
    transfer_subscribe: (a) => {
      pushTransfers = sender(a.channel);
      if (params.has("transfers")) {
        const L = (path: string): FileRef => ({ side: { type: "local" }, path: `${LOCAL_HOME}\\${path}` });
        const W = (path: string, hostId = "h-web1"): FileRef => ({ side: { type: "remote", hostId }, path: `${REMOTE_HOME}/${path}` });
        for (const t of [
          make({ source: L("composer.json"), target: W("composer.json") }, { state: "done", doneBytes: 2104, totalBytes: 2104 }),
          make({ source: L("storage"), target: W("storage") }, { state: "failed", error: { code: "permissionDenied", message: "/var/www/shop/storage: permission denied", detail: null } }),
          make({ source: W("backup-2026-11-17.sql.gz"), target: L("backup-2026-11-17.sql.gz") }, { state: "paused", totalBytes: 418_220_114, doneBytes: 171_000_000 }),
          make({ source: L("deploy.sh"), target: W("deploy.sh") }, { state: "conflict", totalBytes: 1490 }),
          make({ source: L("public"), target: W("public", "h-web2") }, { state: "paused", totalBytes: 88_400_000, doneBytes: 51_200_000, totalFiles: 1240, doneFiles: 702 }),
        ]) transfers.set(t.id, t);
      }
      pushTransfers([...transfers.values()]);
    },
    transfer_enqueue: (a) => {
      const list = (a.requests as TransferRequest[]).map((r) => make(r, siblings(r.target).some((e) => e.path === r.target.path) ? { state: "conflict" } : {}));
      list.forEach(put);
      startTicking();
      return list.map((t) => t.id);
    },
    transfer_pause: (a) => put({ ...transfers.get(a.id)!, state: "paused", bytesPerSecond: 0 }),
    transfer_resume: (a) => (put({ ...transfers.get(a.id)!, state: "running" }), void startTicking()),
    transfer_retry: (a) => (put({ ...transfers.get(a.id)!, state: "queued", error: null }), void startTicking()),
    transfer_cancel: (a) => put({ ...transfers.get(a.id)!, state: "cancelled", bytesPerSecond: 0 }),
    transfer_resolve: (a) => (put({ ...transfers.get(a.id)!, state: a.policy === "skip" ? "skipped" : "queued" }), void startTicking()),
    transfer_clear_finished: () => [...transfers.values()].filter((t) => ["done", "skipped", "failed", "cancelled"].includes(t.state)).forEach((t) => transfers.delete(t.id)),

    db_test: async (a) => (await wait(400), VERSIONS[(a.connection as DbConnection).driver]),
    db_open: async (a) => {
      const c = db.dbConnection.find((d) => d.id === a.connectionId) ?? fail("notFound");
      if (c.hostId) await connect(c.hostId);
      await wait(120);
      const id = ids();
      sessions.set(id, c);
      return id;
    },
    db_close: (a) => void sessions.delete(a.sessionId),
    db_children: async (a) => (await wait(60), childrenOf(driverOf(a), a.path) ?? children(a.path)),
    db_statement_at: (a) => statementAt(a.driver, a.sql, a.offset),
    db_completion: () => ["customers", "coupons", "stock", "events", "order_items", "payments", "orders", "products"].map((name) => ({ schema: "public", name, columns: ORDERS.map((c) => c.name) })),
    db_ddl: () => "CREATE TABLE public.orders (\n  id bigint PRIMARY KEY,\n  customer varchar(120) NOT NULL,\n  status varchar(20) NOT NULL,\n  total numeric(12, 2) NOT NULL\n);",
    db_inspect: (a) => dangersOf(a.sql),
    db_execute: (a) => {
      const id = ids();
      const send = sender<QueryEvent>(a.channel);
      const driver = driverOf(a);
      const list = statementsOf(driver, a.sql);
      setTimeout(() => {
        for (const [index, sql] of list.entries()) {
          send({ type: "statement", index, sql });
          const last = index === list.length - 1;
          if (/\bbroken\b/i.test(sql)) {
            send({ type: "failed", index, error: { code: "database", message: 'relation "broken" does not exist', detail: "SQLSTATE 42P01, position 15" } });
            return send({ type: "finished" });
          }
          const own = resultOf(driver, sql);
          if (own) {
            send({ type: "columns", index, columns: own.columns, editable: null });
            send({ type: "rows", index, rows: own.rows });
            send({ type: "statementDone", index, rowsAffected: 0, rowsReturned: own.rows.length, elapsedMs: 4 });
          } else if (/^(select|with)\b/i.test(sql)) {
            send({ type: "columns", index, columns: ORDERS, editable: /\borders\b/i.test(sql) ? { table: { schema: "public", name: "orders" }, keyColumns: ["id"] } : null });
            const q: Query = { send, sql, at: 0, total: totalFor(sql), size: params.has("all") ? 1e9 : a.pageSize, index };
            if (last) {
              queries.set(id, q);
              return page(id);
            }
            send({ type: "rows", index, rows: Array.from({ length: 20 }, (_, i) => order(i)) });
            send({ type: "statementDone", index, rowsAffected: 0, rowsReturned: 20, elapsedMs: 12 });
          } else send({ type: "statementDone", index, rowsAffected: 3, rowsReturned: 0, elapsedMs: 9 });
        }
        send({ type: "finished" });
      }, 80);
      history.unshift({ id: ids(), connectionId: sessions.get(a.sessionId)!.id, sql: a.sql, executedAt: Date.now(), elapsedMs: 38, rows: totalFor(a.sql), error: null });
      return id;
    },
    db_fetch_more: (a) => void setTimeout(() => page(a.queryId), 60),
    db_cancel: (a) => {
      const q = queries.get(a.queryId);
      queries.delete(a.queryId);
      q?.send({ type: "failed", index: q.index, error: { code: "cancelled", message: "", detail: null } });
      q?.send({ type: "finished" });
    },
    db_explain: async () => (await wait(150), "Limit  (cost=0.43..18.21 rows=100 width=96)\n  ->  Index Scan Backward using orders_created_at_idx on orders  (cost=0.43..32714.10 rows=184213 width=96)\n        Filter: ((status)::text = 'paid'::text)"),
    db_preview_edits: (a) => (a.edits as RowEdit[]).map((e) => {
      const where = "key" in e ? e.key.map((k) => `"${k.column}" = ${quote(k.value)}`).join(" AND ") : "";
      if (e.type === "delete") return `DELETE FROM "public"."orders" WHERE ${where};`;
      if (e.type === "insert") return `INSERT INTO "public"."orders" (${e.values.map((v) => `"${v.column}"`).join(", ")}) VALUES (${e.values.map((v) => quote(v.value)).join(", ")});`;
      return `UPDATE "public"."orders" SET ${e.changes.map((c) => `"${c.column}" = ${quote(c.value)}`).join(", ")} WHERE ${where};`;
    }),
    db_apply_edits: async (a) => (await wait(200), a.edits.length),
    db_export: (a) => job(a, "rows", 1842),
    db_csv_preview: () => ({ delimiter: ";", rows: [["customer", "status", "total", "obs"], ["Ana Lima", "paid", "129.90", ""], ["Caio Reis", "shipped", "54.00", "fragile"], ["Lia Prado", "paid", "310.45", ""]] }),
    db_csv_import: async (a) => (await job(a, "rows", 1200), 1200),
    db_history: (a) => history.filter((h) => (!a.connectionId || h.connectionId === a.connectionId) && h.sql.includes(a.search)).slice(0, a.limit),
    db_history_clear: () => void (history.length = 0),
    db_dump: (a) => job(a, "bytes", 48_000_000),
    db_restore: (a) => job(a, "bytes", 48_000_000),

    sync_status: () => sync,
    sync_configure: async () => (await wait(400), setSync({ phase: { state: "idle" }, provider: "Cloudflare R2, bucket portopus-sync", lastSync: Date.now() })),
    sync_join: async () => (await wait(400), setSync({ phase: { state: "idle" }, provider: "Cloudflare R2, bucket portopus-sync", lastSync: Date.now() })),
    sync_oauth: () => wait(500),
    sync_oauth_configured: () => ["googleDrive"],
    sync_disable: () => setSync({ phase: { state: "off" }, provider: null }),
    sync_now: async () => {
      setSync({ phase: { state: "syncing" } });
      await wait(700);
      setSync({ phase: { state: "idle" }, lastSync: Date.now() });
    },
    sync_set_include_secrets: (a) => setSync({ includeSecrets: a.enabled }),
    sync_devices: () => [
      { id: "dev-1", name: "Alex's desktop", platform: "Windows 11", lastSeen: now, current: true },
      { id: "dev-2", name: "Alex's MacBook", platform: "macOS 26", lastSeen: now - 7_200_000, current: false },
      { id: "dev-3", name: "thinkpad", platform: "Ubuntu 26.04", lastSeen: now - 21 * 86_400_000, current: false },
    ],
    sync_remove_device: () => undefined,
    sync_rotate_key: (a) => a.password === "wrong" && fail("wrongPassword"),
    sync_conflicts: () => (params.has("empty") ? [] : conflicts),
    sync_restore_conflict: (a) => void (conflicts = conflicts.filter((c) => c.id !== a.id)),
    sync_dismiss_conflict: (a) => void (conflicts = conflicts.filter((c) => c.id !== a.id)),
    backup_export: () => wait(300),
    backup_import: () => wait(300),
    op_cancel: (a) => void cancelled.add(a.opId),

    device_pick: (a) => (a.options.directory ? ["/data/user/0/dev.portopus.app/files/picked/Sync"] : ["/data/user/0/dev.portopus.app/cache/picked/file.csv"]),
    device_pick_save: (a) => `/data/user/0/dev.portopus.app/cache/saved/${a.name}`,
    device_deliver: () => undefined,
    device_bars: () => undefined,
    device_keys: () => undefined,
    device_hide: () => undefined,
    device_latest_version: () => wait(300).then(() => (params.has("update") ? { version: "0.2.0", url: "https://github.com/victorscatolon/portopus/releases/tag/v0.2.0" } : null)),
    "plugin:app|register_listener": () => undefined,
    "plugin:app|registerListener": () => undefined,
    "plugin:app|remove_listener": () => undefined,

    "plugin:event|listen": (a) => {
      const id = nextCallback++;
      listeners.set(id, { event: a.event, handler: a.handler });
      return id;
    },
    "plugin:event|unlisten": (a) => void listeners.delete(a.eventId),
    "plugin:window|show": () => undefined,
    "plugin:window|set_focus": () => undefined,
    "plugin:window|set_theme": () => undefined,
    "plugin:window|destroy": () => undefined,
    "plugin:app|version": () => "0.1.0",
    "plugin:updater|check": () => wait(300).then(() => (params.has("update") ? { rid: 9001, currentVersion: "0.1.0", version: "0.2.0", body: "Added\n- Terminal: search in the scrollback.\n\nFixed\n- Files: the queue keeps its order after a retry.", rawJson: {} } : null)),
    "plugin:updater|download": async (a) => {
      const send = sender(a.onEvent);
      send({ event: "Started", data: { contentLength: 4 } });
      for (let i = 0; i < 4; i++) {
        await wait(100);
        send({ event: "Progress", data: { chunkLength: 1 } });
      }
      return 9002;
    },
    "plugin:updater|install": () => undefined,
    update_restart: () => undefined,
    "plugin:resources|close": () => undefined,
    "plugin:dialog|open": (a) => (a.options.directory ? "C:\\Users\\alex\\Sync" : a.options.multiple ? ["C:\\Users\\alex\\billing.json"] : "C:\\Users\\alex\\file.csv"),
    "plugin:dialog|save": (a) => `C:\\Users\\alex\\${a.options.defaultPath ?? "file"}`,
    "plugin:clipboard-manager|write_text": (a) => void (clipboard = a.text),
    "plugin:clipboard-manager|read_text": () => clipboard || fail("notFound", "the clipboard has no text"),
    terminal_clipboard: (): TerminalClip => (clipFiles.length ? { type: "files", paths: clipFiles } : clipboard ? { type: "text", text: clipboard } : { type: "empty" }),
    terminal_send_files: (a) => wait(300).then(() => (a.paths as string[]).map((p) => `/home/deck/.cache/portopus/inbox/1f2e3d4c-${p.split(/[\\/]/).pop()}`)),
    "plugin:opener|open_url": () => undefined,
  };
  let clipboard = "";
  let clipFiles: string[] = [];

  const w = window as unknown as MockWindow;
  w.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main", windowLabel: "main" } },
    transformCallback: (cb: (data: unknown) => void) => (callbacks.set(nextCallback, cb), nextCallback++),
    unregisterCallback: (id: number) => callbacks.delete(id),
    invoke: async (cmd: string, args: Args = {}, options?: { headers?: Record<string, string> }) => {
      calls.push({ cmd, args });
      const run = commands[cmd] ?? observe[cmd] ?? boards[cmd] ?? forge[cmd] ?? desktop.commands[cmd] ?? containers.commands[cmd] ?? mcp.commands[cmd];
      const note = notes.run(cmd, args, options?.headers) ?? api.run(cmd, args);
      if (note) return (await note).value;
      if (!run) return fail("unsupported", `mock: ${cmd}`);
      return run(args);
    },
  };
  w.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: (_: string, id: number) => listeners.delete(id) };
  w.__mock = { get calls() { return calls.map((c) => c.cmd); }, args: (cmd) => calls.filter((c) => c.cmd === cmd).map((c) => c.args), copyFiles: (paths) => void (clipFiles = paths), notes: notes.control, api: api.control, desktop: desktop.control, containers: containers.control, mcp, emit: (event, payload) => {
    if (event === "vault:changed") Object.assign(vault, payload);
    emit(event, payload);
  } };
}
