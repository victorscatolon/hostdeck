import type { CompletionTable } from "@/ipc/bindings/CompletionTable";
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import type { TableRef } from "@/ipc/bindings/TableRef";

export function quoteIdent(name: string, driver: DbDriver): string {
  return driver === "mysql" ? `\`${name.replaceAll("`", "``")}\`` : `"${name.replaceAll('"', '""')}"`;
}
export const tableName = (t: TableRef, driver: DbDriver) =>
  (t.schema ? `${quoteIdent(t.schema, driver)}.` : "") + quoteIdent(t.name, driver);
export const selectAll = (t: TableRef, driver: DbDriver) => `SELECT * FROM ${tableName(t, driver)};`;
export const tableLabel = (t: TableRef) => (t.schema ? `${t.schema}.${t.name}` : t.name);

export type CompletionSchema = Record<string, string[] | Record<string, string[]>>;

/** Formato do lang-sql: tabelas soltas na raiz e tabelas com schema aninhadas. */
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
