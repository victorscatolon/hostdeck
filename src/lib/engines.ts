import type { DbDriver } from "@/ipc/bindings/DbDriver";
import type { TlsMode } from "@/ipc/bindings/TlsMode";

/** What each database offers beyond running statements. The core refuses the rest too. */
export interface Engine {
  /** Speaks SQL: formatting, `INSERT` export and running `.sql` files. */
  sql: boolean;
  explain: boolean;
  /** EXPLAIN that runs the statement and measures it. */
  analyze: boolean;
  /** Rows can be edited in the grid and imported from CSV. */
  edit: boolean;
  ddl: boolean;
  dump: boolean;
  /** Login without a username is common. */
  anonymous: boolean;
  tls: readonly TlsMode[];
  defaultTls: TlsMode;
}
const ALL_TLS = ["disabled", "preferred", "required", "verifyCa", "verifyFull"] as const;
/** Without negotiation: the port either speaks TLS or does not. */
const FIXED_TLS = ["disabled", "required", "verifyFull"] as const;
const full: Engine = { sql: true, explain: true, analyze: true, edit: true, ddl: true, dump: true, anonymous: false, tls: ALL_TLS, defaultTls: "preferred" };

export const ENGINES: Record<DbDriver, Engine> = {
  postgres: full,
  mysql: full,
  sqlite: full,
  sqlserver: { ...full, analyze: false, dump: false, tls: ["disabled", "preferred", "required", "verifyFull"] },
  oracle: { ...full, analyze: false, dump: false, tls: ["disabled", "verifyFull"], defaultTls: "disabled" },
  clickhouse: { ...full, analyze: false, edit: false, dump: false, anonymous: true, tls: FIXED_TLS, defaultTls: "disabled" },
  mongodb: { sql: false, explain: false, analyze: false, edit: false, ddl: true, dump: false, anonymous: true, tls: FIXED_TLS, defaultTls: "disabled" },
  redis: { sql: false, explain: false, analyze: false, edit: false, ddl: false, dump: false, anonymous: true, tls: FIXED_TLS, defaultTls: "disabled" },
};
export const DRIVERS = Object.keys(ENGINES) as DbDriver[];

/** `mongodb://user:password@host`: the password belongs in the vault, not in the address. */
export function splitCredentials(address: string): { address: string; username: string; password: string } | null {
  const m = /^(mongodb(?:\+srv)?:\/\/)([^@/]*)@(.*)$/.exec(address.trim());
  if (!m) return null;
  const decode = (s: string) => {
    try {
      return decodeURIComponent(s);
    } catch {
      return s;
    }
  };
  const [user, ...rest] = m[2].split(":");
  const password = decode(rest.join(":"));
  // Atlas gives the address with "<db_password>" in the place of the password.
  return { address: m[1] + m[3], username: decode(user), password: /^<.*>$/.test(password) ? "" : password };
}
export const isMongoUri = (address: string) => /^mongodb(\+srv)?:\/\/[^/?\s]+(\/\S*|\?\S*)?$/.test(address.trim());
/** Server, port and database of a connection string without credentials. `null` when it needs more than that. */
export function mongoServer(uri: string): { address: string; port: number; database: string } | null {
  const m = /^mongodb:\/\/(\[[^\]]+\]|[^/?,:]+)(?::(\d+))?(?:\/([^?]*))?(?:\?.*)?$/.exec(uri.trim());
  return m && { address: m[1].replace(/^\[|\]$/g, ""), port: Number(m[2] ?? 27017), database: m[3] ?? "" };
}
