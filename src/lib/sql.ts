import type { CompletionTable } from "@/ipc/bindings/CompletionTable";
import type { DbConnection } from "@/ipc/bindings/DbConnection";
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import type { TableRef } from "@/ipc/bindings/TableRef";

export function quoteIdent(name: string, driver: DbDriver): string {
  if (driver === "mysql") return `\`${name.replaceAll("`", "``")}\``;
  // There, the backslash also escapes inside identifiers.
  if (driver === "clickhouse") return `\`${name.replaceAll("\\", "\\\\").replaceAll("`", "``")}\``;
  if (driver === "sqlserver") return `[${name.replaceAll("]", "]]")}]`;
  return `"${name.replaceAll('"', '""')}"`;
}
export const tableName = (t: TableRef, driver: DbDriver) =>
  (t.schema ? `${quoteIdent(t.schema, driver)}.` : "") + quoteIdent(t.name, driver);

/** Redis reads each type with a different command. Long ones start with the first thousand. */
function redisRead(key: string, type: string | null): string {
  // JSON escapes other control characters as \uXXXX, which Redis does not read.
  const k = JSON.stringify(key).replace(/\\u00([0-9a-f]{2})/g, "\\x$1");
  switch (type) {
    case "hash":
      return `HGETALL ${k}`;
    case "list":
      return `LRANGE ${k} 0 999`;
    case "set":
      return `SSCAN ${k} 0 COUNT 1000`;
    case "zset":
      return `ZRANGE ${k} 0 999 WITHSCORES`;
    case "stream":
      return `XRANGE ${k} - + COUNT 1000`;
    case "ReJSON-RL":
      return `JSON.GET ${k}`;
    case "string":
      return `GET ${k}`;
    default:
      return `TYPE ${k}`;
  }
}
/** Statement that shows a table; `type` is the detail that came with it in the tree. */
export function selectAll(t: TableRef, driver: DbDriver, type: string | null = null): string {
  if (driver === "mongodb") return `db${t.schema ? `.getSiblingDB(${JSON.stringify(t.schema)})` : ""}.getCollection(${JSON.stringify(t.name)}).find({})`;
  if (driver === "redis") return `${t.schema ? `SELECT ${t.schema.replace(/^db/, "")}\n` : ""}${redisRead(t.name, type)}`;
  return `SELECT * FROM ${tableName(t, driver)};`;
}
/** Schema whose tables can be written without a prefix. */
export function defaultSchema(c: Pick<DbConnection, "driver" | "database" | "username">): string | null {
  if (c.driver === "postgres") return "public";
  if (c.driver === "sqlserver") return "dbo";
  if (c.driver === "oracle") return c.username.toUpperCase();
  return c.database || (c.driver === "clickhouse" ? "default" : null);
}
export const tableLabel = (t: TableRef) => (t.schema ? `${t.schema}.${t.name}` : t.name);

export type CompletionSchema = Record<string, string[] | Record<string, string[]>>;

/** lang-sql format: loose tables at the root and tables with a schema nested. */
export function completionSchema(tables: CompletionTable[]): CompletionSchema {
  const out: Record<string, string[] | Record<string, string[]>> = Object.create(null) as CompletionSchema;
  for (const t of tables) {
    if (!t.schema) {
      out[t.name] = t.columns;
      continue;
    }
    const at = out[t.schema];
    if (at && !Array.isArray(at)) at[t.name] = t.columns;
    else out[t.schema] = { [t.name]: t.columns };
  }
  return out;
}
