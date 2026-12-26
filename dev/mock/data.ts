import type { CellKind } from "@/ipc/bindings/CellKind";
import type { FileEntry } from "@/ipc/bindings/FileEntry";
import type { EntityMap, EditableKind } from "@/ipc/commands";
import { localDay } from "@/lib/credentials";
import { boardEntities } from "./boards";
import { forgeAccounts } from "./forge";
import { observeEntities } from "./observe/dashboards";
import { newAuth, newCredential, newDb, newDesktop, newForward, newHost, newTerminalConnection } from "@/lib/defaults";

const day = 86_400_000;
export const now = Date.UTC(2026, 10, 18, 14, 32);
type Db = { [K in EditableKind]: EntityMap[K][] };

const host = (id: string, name: string, address: string, patch: Partial<EntityMap["host"]>): EntityMap["host"] => ({ ...newHost(), id, name, address, username: "deploy", ...patch });

const credential = (id: string, name: string, patch: Partial<EntityMap["credential"]>): EntityMap["credential"] => ({ ...newCredential(), id, name, secretId: `s-${id}`, ...patch });
/** Relative to the real day, so that the expiry marks do not change with time. */
const inDays = (n: number) => {
  const d = new Date();
  d.setDate(d.getDate() + n);
  return localDay(d);
};
/** Values that "stayed on the other device". */
export const ABSENT_SECRETS = ["s-k-backup"];

export function entities(empty: boolean): Db {
  const none: Db = { group: [], host: [], identity: [], dbConnection: [], snippet: [], savedQuery: [], forward: [], workspace: [], credential: [], remoteDesktop: [], terminalConnection: [], boardAccount: [], boardLink: [], forgeAccount: [], ...observeEntities(true) };
  if (empty) return none;
  return {
    group: [
      { id: "g-shop", name: "Online shop", scope: "host", parentId: null, color: "blue", sort: 1 },
      { id: "g-shop-prod", name: "Production", scope: "host", parentId: "g-shop", color: null, sort: 1 },
      { id: "g-shop-staging", name: "Staging", scope: "host", parentId: "g-shop", color: null, sort: 2 },
      { id: "g-internal", name: "Internal tools", scope: "host", parentId: null, color: "green", sort: 2 },
      { id: "g-bi", name: "Analytics", scope: "database", parentId: null, color: "olive", sort: 1 },
      { id: "g-bi-dev", name: "Drafts", scope: "database", parentId: "g-bi", color: null, sort: 1 },
      { id: "g-a-shop", name: "Online shop", scope: "api", parentId: null, color: "blue", sort: 1 },
      { id: "g-a-int", name: "Internal tools", scope: "api", parentId: null, color: "green", sort: 2 },
      { id: "g-r-office", name: "Office", scope: "remote", parentId: null, color: "green", sort: 1 },
      { id: "g-r-net", name: "Network", scope: "remote", parentId: "g-r-office", color: null, sort: 1 },
      { id: "g-p-shop", name: "Online shop", scope: "credential", parentId: null, color: "blue", sort: 1 },
      { id: "g-p-pay", name: "Payments", scope: "credential", parentId: "g-p-shop", color: "pink", sort: 1 },
      { id: "g-p-infra", name: "Infrastructure", scope: "credential", parentId: null, color: "green", sort: 2 },
    ],
    host: [
      host("h-web1", "web-01", "10.20.0.11", { os: "ubuntu", groupId: "g-shop-prod", environment: "production", tags: ["nginx", "php"], favorite: true, jumpHostIds: ["h-bastion"], identityId: "i-deploy" }),
      host("h-web2", "web-02", "10.20.0.12", { os: "ubuntu", groupId: "g-shop-prod", environment: "production", tags: ["nginx", "php"], jumpHostIds: ["h-bastion"], identityId: "i-deploy" }),
      host("h-db1", "db-primary", "10.20.0.21", { os: "debian", groupId: "g-shop-prod", environment: "production", tags: ["postgres"], color: "indigo", username: "postgres" }),
      host("h-hml", "shop-staging", "staging.shop.example.com", { os: "rocky", groupId: "g-shop-staging", environment: "staging", tags: ["nginx", "postgres"], port: 2222 }),
      host("h-git", "gitea", "git.internal.example.com", { os: "alpine", groupId: "g-internal", tags: ["docker"], username: "git-admin" }),
      host("h-mon", "monitoring", "10.30.0.5", { os: "fedora", groupId: "g-internal", tags: ["docker", "grafana"], color: "cyan" }),
      host("h-bastion", "bastion", "bastion.example.com", { os: "freebsd", tags: ["access"], favorite: true, username: "alex", auth: { ...newAuth(), passwordSecretId: "s-1" } }),
      host("h-ftp", "hosted-site", "ftp.hosting.example.com", { protocol: "ftps", port: 21, username: "site", tags: ["hosting"] }),
      host("h-dev", "vm-local", "192.168.56.10", { os: "arch", environment: "dev", username: "dev" }),
    ],
    identity: [
      { id: "i-deploy", name: "Deploy", username: "deploy", auth: { ...newAuth(), methods: ["privateKey"], keySecretId: "s-2" } },
      { id: "i-personal", name: "Personal", username: "alex", auth: { ...newAuth(), methods: ["agent", "keyboardInteractive"] } },
    ],
    dbConnection: [
      { ...newDb(), id: "d-shop", name: "shop (primary)", hostId: "h-db1", username: "app", database: "shop", environment: "production", tags: ["postgres"] },
      { ...newDb(), id: "d-hml", name: "shop-staging", hostId: "h-hml", username: "app", database: "shop", environment: "staging" },
      { ...newDb(), id: "d-graf", name: "grafana", hostId: "h-mon", driver: "mysql", port: 3306, username: "grafana", database: "grafana" },
      { ...newDb(), id: "d-local", groupId: "g-bi-dev", name: "reports.db", driver: "sqlite", filePath: "D:\\data\\reports.db", environment: "dev" },
      { ...newDb(), id: "d-dw", groupId: "g-bi", name: "warehouse", driver: "postgres", address: "dw.example.com", username: "readonly", readOnly: true },
      { ...newDb(), id: "d-erp", groupId: "g-bi", name: "erp", driver: "sqlserver", port: 1433, address: "erp.example.com", username: "reports", database: "erp" },
      { ...newDb(), id: "d-billing", groupId: "g-bi", name: "billing", driver: "oracle", port: 1521, tls: "disabled", address: "billing.example.com", username: "app", database: "FREEPDB1" },
      { ...newDb(), id: "d-metrics", groupId: "g-bi", name: "analytics", driver: "clickhouse", port: 8123, tls: "disabled", address: "metrics.example.com", username: "default", database: "analytics" },
      { ...newDb(), id: "d-catalog", groupId: "g-bi-dev", name: "catalog", driver: "mongodb", port: 27017, tls: "disabled", username: "app", database: "shop", environment: "dev" },
      { ...newDb(), id: "d-cache", groupId: "g-bi-dev", name: "cache", driver: "redis", port: 6379, tls: "disabled", database: "0", environment: "dev" },
    ],
    remoteDesktop: [
      { ...newDesktop(), id: "r-office", groupId: "g-r-office", name: "office-pc", address: "office-pc.example.com", username: "alex", domain: "EXAMPLE", passwordSecretId: "s-r-office", tags: ["windows"] },
      { ...newDesktop(), id: "r-mon", name: "monitoring desktop", protocol: "vnc", port: 5900, hostId: "h-mon", address: "127.0.0.1", tags: ["grafana"] },
    ],
    terminalConnection: [
      { ...newTerminalConnection(), id: "t-switch", groupId: "g-r-net", name: "core-switch", hostId: "h-bastion", address: "10.0.0.2", environment: "production", color: "pink", tags: ["network"] },
      { ...newTerminalConnection(), id: "t-router", groupId: "g-r-net", name: "router console", kind: "serial", baudRate: 9600, tags: ["network"] },
    ],
    snippet: [
      { id: "sn-1", name: "Restart service", body: "sudo systemctl restart {{service:nginx}}\nsudo systemctl status {{service:nginx}} --no-pager", description: "Restarts it and shows the status", tags: ["systemd"], credentials: {} },
      { id: "sn-2", name: "Disk usage", body: "df -h {{path:/}}", description: "", tags: [], credentials: {} },
      { id: "sn-3", name: "Latest Nginx errors", body: "sudo tail -n {{lines:50}} /var/log/nginx/error.log", description: "Last lines of the error log", tags: ["nginx"], credentials: {} },
    ],
    savedQuery: [
      { id: "q-1", name: "Today's orders", sql: "SELECT id, status, total\nFROM public.orders\nWHERE created_at >= current_date\nORDER BY created_at DESC;", connectionId: "d-shop", tags: [] },
    ],
    forward: [
      { ...newForward(), id: "f-1", name: "Grafana", hostId: "h-mon", bindPort: 3000, targetPort: 3000, autoStart: true },
      { ...newForward(), id: "f-2", name: "Exit through the bastion", hostId: "h-bastion", kind: "dynamic", bindPort: 1080 },
      { ...newForward(), id: "f-3", name: "Test webhook", hostId: "h-hml", kind: "remote", bindPort: 9000, targetPort: 8080 },
    ],
    workspace: [],
    ...observeEntities(false),
    ...boardEntities(),
    forgeAccount: forgeAccounts(),
    credential: [
      credential("k-git", "GitHub deploy token", { username: "shop-bot", url: "https://github.com/settings/tokens", groupId: "g-p-shop", tags: ["ci", "git"], favorite: true, expiresAt: inDays(6), notes: "Read-only access to the shop repositories." }),
      credential("k-pay", "Payment gateway", { kind: "apiKey", username: "acct_example", url: "dashboard.example.com/keys", groupId: "g-p-pay", tags: ["production"], fields: [{ id: "f-hook", label: "Webhook secret", secretId: "s-k-hook" }, { id: "f-codes", label: "Recovery codes", secretId: "s-k-codes" }], totpSecretId: "s-k-pay-totp" }),
      credential("k-mail", "Mail sender", { kind: "apiKey", groupId: "g-p-shop", expiresAt: inDays(-3), tags: ["smtp"] }),
      credential("k-cloud", "Cloud console", { kind: "password", username: "alex@example.com", url: "https://console.example.com", groupId: "g-p-infra", totpSecretId: "s-k-cloud-totp", expiresAt: inDays(120) }),
      credential("k-backup", "Backup encryption key", { kind: "privateKey", groupId: "g-p-infra", notes: "Kept on the office desktop." }),
      credential("k-wifi", "Office Wi-Fi", { kind: "other", secretId: null, fields: [{ id: "f-guest", label: "Guest network", secretId: "s-k-guest" }] }),
    ],
  };
}

const entry = (dir: string, name: string, patch: Partial<FileEntry> = {}): FileEntry => ({
  name, path: dir === "/" ? `/${name}` : dir.includes("\\") ? `${dir.replace(/\\$/, "")}\\${name}` : `${dir}/${name}`,
  kind: "file", targetIsDir: false, size: 0, modified: now - (name.length * 7 * day) / 5, mode: 0o644, owner: "deploy", group: "www-data", hidden: name.startsWith("."), ...patch,
});
const dir = (parent: string, name: string) => entry(parent, name, { kind: "dir", mode: 0o755 });

/** In-memory file system, per side. */
export function tree(remote: boolean): Map<string, FileEntry[]> {
  if (!remote) {
    const d = "C:\\Users\\alex\\projects\\shop";
    const local = (e: FileEntry): FileEntry => ({ ...e, mode: null, owner: null, group: null });
    return new Map([
      ["/", [local({ ...dir("/", "C:"), path: "C:\\" })]],
      ["C:\\", [local(dir("C:\\", "Users"))]],
      ["C:\\Users", [local(dir("C:\\Users", "alex"))]],
      ["C:\\Users\\alex", [local(dir("C:\\Users\\alex", "projects"))]],
      ["C:\\Users\\alex\\projects", [local(dir("C:\\Users\\alex\\projects", "shop"))]],
      [d, [dir(d, "app"), dir(d, "public"), dir(d, "storage"), entry(d, ".env", { size: 812 }), entry(d, "composer.json", { size: 2104 }), entry(d, "deploy.sh", { size: 1490 }), entry(d, "README.md", { size: 5320 }), entry(d, "october-report.pdf", { size: 3_482_110 })].map(local)],
      [`${d}\\app`, [entry(`${d}\\app`, "index.php", { size: 940 })].map(local)],
      [`${d}\\public`, []],
      [`${d}\\storage`, []],
    ]);
  }
  const w = "/var/www/shop";
  return new Map([
    ["/", ["bin", "etc", "home", "var"].map((n) => dir("/", n))],
    ["/bin", []],
    ["/etc", [dir("/etc", "nginx"), entry("/etc", "hosts", { size: 220 })]],
    ["/etc/nginx", [entry("/etc/nginx", "nginx.conf", { size: 1480 })]],
    ["/home", [dir("/home", "deploy")]],
    ["/home/deploy", []],
    ["/var", [dir("/var", "log"), dir("/var", "www")]],
    ["/var/log", Array.from({ length: 5000 }, (_, i) => entry("/var/log", `app-${String(i).padStart(4, "0")}.log`, { size: i * 977 }))],
    ["/var/www", [dir("/var/www", "shop")]],
    [w, [
      dir(w, "app"), dir(w, "bootstrap"), dir(w, "public"), dir(w, "releases"), dir(w, "storage"),
      entry(w, "current", { kind: "symlink", targetIsDir: true, mode: 0o777 }),
      entry(w, ".env", { size: 934, mode: 0o600 }), entry(w, ".htaccess", { size: 603 }), entry(w, "artisan", { size: 1686, mode: 0o755 }),
      entry(w, "backup-2026-11-17.sql.gz", { size: 418_220_114 }), entry(w, "composer.json", { size: 2098 }), entry(w, "composer.lock", { size: 312_440 }),
      entry(w, "orders-migration.sql", { size: 1204 }), entry(w, "nginx.conf", { size: 1480 }), entry(w, "package.json", { size: 980 }), entry(w, "robots.txt", { size: 24 }),
    ]],
    ...["app", "bootstrap", "public", "releases", "storage", "current"].map((n): [string, FileEntry[]] => [`${w}/${n}`, []]),
  ]);
}
export const LOCAL_HOME = "C:\\Users\\alex\\projects\\shop";
export const REMOTE_HOME = "/var/www/shop";

export const TEXTS: Record<string, string> = {
  "nginx.conf": `server {\n    listen 443 ssl;\n    server_name shop.example.com;\n    root /var/www/shop/public;\n\n    # Static files with a long cache\n    location ~* \\.(css|js|woff2)$ {\n        expires 30d;\n        add_header Cache-Control "public, immutable";\n    }\n\n    location / {\n        try_files $uri $uri/ /index.php?$query_string;\n    }\n}\n`,
  "orders-migration.sql": "BEGIN;\nALTER TABLE orders ADD COLUMN notes text;\nCREATE INDEX orders_status_idx ON orders (status);\nCOMMIT;\n",
};

export const ORDERS: { name: string; dbType: string; kind: CellKind }[] = [
  { name: "id", dbType: "int8", kind: "integer" },
  { name: "customer", dbType: "varchar", kind: "text" },
  { name: "status", dbType: "varchar", kind: "text" },
  { name: "total", dbType: "numeric", kind: "decimal" },
  { name: "items", dbType: "int4", kind: "integer" },
  { name: "paid", dbType: "bool", kind: "boolean" },
  { name: "created_at", dbType: "timestamptz", kind: "dateTime" },
  { name: "coupon", dbType: "varchar", kind: "text" },
  { name: "data", dbType: "jsonb", kind: "json" },
];
const NAMES = ["Ana Beatriz Lima", "Carlos Menezes", "Fernanda Rocha", "João Pedro Alves", "Mariana Couto", "Rafael Teixeira", "Sofia Nakamura", "Tiago Barros"];
const STATUS = ["paid", "shipped", "delivered", "pending", "cancelled"];
export function order(i: number): (string | null)[] {
  const cents = (i * 7919) % 250_000;
  return [
    // Above 2^53: any pass through Number would show on screen.
    `90071992547${String(409_930 + i).padStart(8, "0")}`,
    NAMES[(i * 5) % NAMES.length],
    STATUS[(i * 3) % STATUS.length],
    `${Math.trunc(cents / 100)}.${String(cents % 100).padStart(2, "0")}`,
    String(1 + (i % 9)),
    i % 5 === 3 ? "false" : "true",
    new Date(now - i * 733_000).toISOString().replace("T", " ").replace("Z", "+00"),
    i % 4 === 0 ? "BLACK10" : null,
    `{"source": "${i % 2 ? "app" : "site"}", "shipping": "${(i % 40) + 9}.90"}`,
  ];
}
