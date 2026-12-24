import type { CellKind } from "@/ipc/bindings/CellKind";
import type { FileEntry } from "@/ipc/bindings/FileEntry";
import type { EntityMap, EditableKind } from "@/ipc/commands";
import { newAuth, newDb, newForward, newHost } from "@/lib/defaults";

const day = 86_400_000;
export const now = Date.UTC(2026, 10, 18, 14, 32);
type Db = { [K in EditableKind]: EntityMap[K][] };

const host = (id: string, name: string, address: string, patch: Partial<EntityMap["host"]>): EntityMap["host"] => ({ ...newHost(), id, name, address, username: "deploy", ...patch });

export function entities(empty: boolean): Db {
  const none: Db = { group: [], host: [], identity: [], dbConnection: [], snippet: [], savedQuery: [], forward: [], workspace: [] };
  if (empty) return none;
  return {
    group: [
      { id: "g-loja", name: "Loja virtual", parentId: null, color: "blue", sort: 0 },
      { id: "g-loja-prod", name: "Produção", parentId: "g-loja", color: null, sort: 0 },
      { id: "g-loja-hml", name: "Homologação", parentId: "g-loja", color: null, sort: 1 },
      { id: "g-interno", name: "Ferramentas internas", parentId: null, color: "green", sort: 1 },
    ],
    host: [
      host("h-web1", "web-01", "10.20.0.11", { groupId: "g-loja-prod", environment: "production", tags: ["nginx", "php"], favorite: true, jumpHostIds: ["h-bastion"], identityId: "i-deploy" }),
      host("h-web2", "web-02", "10.20.0.12", { groupId: "g-loja-prod", environment: "production", tags: ["nginx", "php"], jumpHostIds: ["h-bastion"], identityId: "i-deploy" }),
      host("h-db1", "db-primary", "10.20.0.21", { groupId: "g-loja-prod", environment: "production", tags: ["postgres"], color: "indigo", username: "postgres" }),
      host("h-hml", "loja-hml", "hml.loja.exemplo.com.br", { groupId: "g-loja-hml", environment: "staging", tags: ["nginx", "postgres"], port: 2222 }),
      host("h-git", "gitea", "git.interno.exemplo.com.br", { groupId: "g-interno", tags: ["docker"], username: "git-admin" }),
      host("h-mon", "monitoramento", "10.30.0.5", { groupId: "g-interno", tags: ["docker", "grafana"], color: "cyan" }),
      host("h-bastion", "bastion", "bastion.exemplo.com.br", { tags: ["acesso"], favorite: true, username: "victor", auth: { ...newAuth(), passwordSecretId: "s-1" } }),
      host("h-ftp", "site-hospedado", "ftp.hospedagem.exemplo.com.br", { protocol: "ftps", port: 21, username: "site", tags: ["hospedagem"] }),
      host("h-dev", "vm-local", "192.168.56.10", { environment: "dev", username: "dev" }),
    ],
    identity: [
      { id: "i-deploy", name: "Deploy", username: "deploy", auth: { ...newAuth(), methods: ["privateKey"], keySecretId: "s-2" } },
      { id: "i-pessoal", name: "Pessoal", username: "victor", auth: { ...newAuth(), methods: ["agent", "keyboardInteractive"] } },
    ],
    dbConnection: [
      { ...newDb(), id: "d-loja", name: "loja (primário)", hostId: "h-db1", username: "app", database: "loja", environment: "production", tags: ["postgres"] },
      { ...newDb(), id: "d-hml", name: "loja-hml", hostId: "h-hml", username: "app", database: "loja", environment: "staging" },
      { ...newDb(), id: "d-graf", name: "grafana", hostId: "h-mon", driver: "mysql", port: 3306, username: "grafana", database: "grafana" },
      { ...newDb(), id: "d-local", name: "relatorios.db", driver: "sqlite", filePath: "D:\\dados\\relatorios.db", environment: "dev" },
      { ...newDb(), id: "d-dw", name: "warehouse", driver: "postgres", address: "dw.exemplo.com.br", username: "leitura", readOnly: true },
    ],
    snippet: [
      { id: "sn-1", name: "Reiniciar serviço", body: "sudo systemctl restart {{servico:nginx}}\nsudo systemctl status {{servico:nginx}} --no-pager", description: "Reinicia e mostra o estado", tags: ["systemd"] },
      { id: "sn-2", name: "Uso de disco", body: "df -h {{caminho:/}}", description: "", tags: [] },
      { id: "sn-3", name: "Últimos erros do Nginx", body: "sudo tail -n {{linhas:50}} /var/log/nginx/error.log", description: "Últimas linhas do log de erros", tags: ["nginx"] },
    ],
    savedQuery: [
      { id: "q-1", name: "Pedidos do dia", sql: "SELECT id, status, total\nFROM public.pedidos\nWHERE criado_em >= current_date\nORDER BY criado_em DESC;", connectionId: "d-loja", tags: [] },
    ],
    forward: [
      { ...newForward(), id: "f-1", name: "Grafana", hostId: "h-mon", bindPort: 3000, targetPort: 3000, autoStart: true },
      { ...newForward(), id: "f-2", name: "Saída pelo bastion", hostId: "h-bastion", kind: "dynamic", bindPort: 1080 },
      { ...newForward(), id: "f-3", name: "Webhook de teste", hostId: "h-hml", kind: "remote", bindPort: 9000, targetPort: 8080 },
    ],
    workspace: [],
  };
}

const entry = (dir: string, name: string, patch: Partial<FileEntry> = {}): FileEntry => ({
  name, path: dir === "/" ? `/${name}` : dir.includes("\\") ? `${dir.replace(/\\$/, "")}\\${name}` : `${dir}/${name}`,
  kind: "file", targetIsDir: false, size: 0, modified: now - (name.length * 7 * day) / 5, mode: 0o644, owner: "deploy", group: "www-data", hidden: name.startsWith("."), ...patch,
});
const dir = (parent: string, name: string) => entry(parent, name, { kind: "dir", mode: 0o755 });

/** Sistema de arquivos em memória, por lado. */
export function tree(remote: boolean): Map<string, FileEntry[]> {
  if (!remote) {
    const d = "C:\\Users\\victor\\projetos\\loja";
    const local = (e: FileEntry): FileEntry => ({ ...e, mode: null, owner: null, group: null });
    return new Map([
      ["/", [local({ ...dir("/", "C:"), path: "C:\\" })]],
      ["C:\\", [local(dir("C:\\", "Users"))]],
      ["C:\\Users", [local(dir("C:\\Users", "victor"))]],
      ["C:\\Users\\victor", [local(dir("C:\\Users\\victor", "projetos"))]],
      ["C:\\Users\\victor\\projetos", [local(dir("C:\\Users\\victor\\projetos", "loja"))]],
      [d, [dir(d, "app"), dir(d, "public"), dir(d, "storage"), entry(d, ".env", { size: 812 }), entry(d, "composer.json", { size: 2104 }), entry(d, "deploy.sh", { size: 1490 }), entry(d, "README.md", { size: 5320 }), entry(d, "relatorio-outubro.pdf", { size: 3_482_110 })].map(local)],
      [`${d}\\app`, [entry(`${d}\\app`, "index.php", { size: 940 })].map(local)],
      [`${d}\\public`, []],
      [`${d}\\storage`, []],
    ]);
  }
  const w = "/var/www/loja";
  return new Map([
    ["/", ["bin", "etc", "home", "var"].map((n) => dir("/", n))],
    ["/bin", []],
    ["/etc", [dir("/etc", "nginx"), entry("/etc", "hosts", { size: 220 })]],
    ["/etc/nginx", [entry("/etc/nginx", "nginx.conf", { size: 1480 })]],
    ["/home", [dir("/home", "deploy")]],
    ["/home/deploy", []],
    ["/var", [dir("/var", "log"), dir("/var", "www")]],
    ["/var/log", Array.from({ length: 5000 }, (_, i) => entry("/var/log", `app-${String(i).padStart(4, "0")}.log`, { size: i * 977 }))],
    ["/var/www", [dir("/var/www", "loja")]],
    [w, [
      dir(w, "app"), dir(w, "bootstrap"), dir(w, "public"), dir(w, "releases"), dir(w, "storage"),
      entry(w, "current", { kind: "symlink", targetIsDir: true, mode: 0o777 }),
      entry(w, ".env", { size: 934, mode: 0o600 }), entry(w, ".htaccess", { size: 603 }), entry(w, "artisan", { size: 1686, mode: 0o755 }),
      entry(w, "backup-2026-11-17.sql.gz", { size: 418_220_114 }), entry(w, "composer.json", { size: 2098 }), entry(w, "composer.lock", { size: 312_440 }),
      entry(w, "migracao-pedidos.sql", { size: 1204 }), entry(w, "nginx.conf", { size: 1480 }), entry(w, "package.json", { size: 980 }), entry(w, "robots.txt", { size: 24 }),
    ]],
    ...["app", "bootstrap", "public", "releases", "storage", "current"].map((n): [string, FileEntry[]] => [`${w}/${n}`, []]),
  ]);
}
export const LOCAL_HOME = "C:\\Users\\victor\\projetos\\loja";
export const REMOTE_HOME = "/var/www/loja";

export const TEXTS: Record<string, string> = {
  "nginx.conf": `server {\n    listen 443 ssl;\n    server_name loja.exemplo.com.br;\n    root /var/www/loja/public;\n\n    # Arquivos estáticos com cache longo\n    location ~* \\.(css|js|woff2)$ {\n        expires 30d;\n        add_header Cache-Control "public, immutable";\n    }\n\n    location / {\n        try_files $uri $uri/ /index.php?$query_string;\n    }\n}\n`,
  "migracao-pedidos.sql": "BEGIN;\nALTER TABLE pedidos ADD COLUMN observacao text;\nCREATE INDEX pedidos_status_idx ON pedidos (status);\nCOMMIT;\n",
};

export const PEDIDOS: { name: string; dbType: string; kind: CellKind }[] = [
  { name: "id", dbType: "int8", kind: "integer" },
  { name: "cliente", dbType: "varchar", kind: "text" },
  { name: "status", dbType: "varchar", kind: "text" },
  { name: "total", dbType: "numeric", kind: "decimal" },
  { name: "itens", dbType: "int4", kind: "integer" },
  { name: "pago", dbType: "bool", kind: "boolean" },
  { name: "criado_em", dbType: "timestamptz", kind: "dateTime" },
  { name: "cupom", dbType: "varchar", kind: "text" },
  { name: "dados", dbType: "jsonb", kind: "json" },
];
const NAMES = ["Ana Beatriz Lima", "Carlos Menezes", "Fernanda Rocha", "João Pedro Alves", "Mariana Couto", "Rafael Teixeira", "Sofia Nakamura", "Tiago Barros"];
const STATUS = ["pago", "enviado", "entregue", "aguardando", "cancelado"];
export function pedido(i: number): (string | null)[] {
  const cents = (i * 7919) % 250_000;
  return [
    // Acima de 2^53: qualquer passagem por Number apareceria na tela.
    `90071992547${String(409_930 + i).padStart(8, "0")}`,
    NAMES[(i * 5) % NAMES.length],
    STATUS[(i * 3) % STATUS.length],
    `${Math.trunc(cents / 100)}.${String(cents % 100).padStart(2, "0")}`,
    String(1 + (i % 9)),
    i % 5 === 3 ? "false" : "true",
    new Date(now - i * 733_000).toISOString().replace("T", " ").replace("Z", "+00"),
    i % 4 === 0 ? "BLACK10" : null,
    `{"origem": "${i % 2 ? "app" : "site"}", "frete": "${(i % 40) + 9}.90"}`,
  ];
}
