/** Structure and results of the databases that do not look like the simulated PostgreSQL. */
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import type { DbNode } from "@/ipc/bindings/DbNode";
import type { DbNodeKind } from "@/ipc/bindings/DbNodeKind";
import type { ResultColumn } from "@/ipc/bindings/ResultColumn";
import { order } from "./data";

export const VERSIONS: Record<DbDriver, string> = {
  postgres: "PostgreSQL 17.2",
  mysql: "MySQL 8.4.3",
  sqlite: "SQLite 3.50.4",
  sqlserver: "Microsoft SQL Server 2022",
  oracle: "Oracle Database 23ai Free",
  clickhouse: "ClickHouse 25.8",
  mongodb: "MongoDB 8.0",
  redis: "Redis 8.0",
};

const node = (path: string[], kind: DbNodeKind, hasChildren = true, detail: string | null = null): DbNode => ({ path, name: path.at(-1)!, kind, detail, hasChildren });

const KEYS = [["cart:1042", "hash"], ["config", "string"], ["events", "stream"], ["jobs:emails", "list"], ["online", "set"], ["ranking", "zset"]] as const;
const COLLECTIONS = ["customers", "events", "orders", "products"];

/** `null`: the structure is that of the simulated PostgreSQL. */
export function childrenOf(driver: DbDriver, path: string[]): DbNode[] | null {
  if (driver === "redis") {
    if (!path.length) return [node(["db0"], "database"), node(["db3"], "database")];
    if (path.length === 1) return [node([...path, "tables"], "tableFolder")];
    return KEYS.map(([key, type]) => node([...path, key], "table", false, type));
  }
  if (driver === "mongodb") {
    if (!path.length) return [node(["shop"], "database")];
    if (path.length === 1) return [node([...path, "tables"], "tableFolder"), node([...path, "views"], "viewFolder")];
    if (path.at(-1) === "tables") return COLLECTIONS.map((n) => node([...path, n], "table"));
    if (path.at(-1) === "views") return [];
    if (path.length === 3) return [node([...path, "indexes"], "indexFolder")];
    return [node([...path, "_id_"], "index", false, "_id")];
  }
  const root: Partial<Record<DbDriver, DbNode[]>> = {
    sqlserver: [node(["dbo"], "schema"), node(["sales"], "schema")],
    oracle: [node(["APP"], "schema")],
    clickhouse: [node(["analytics"], "database"), node(["default"], "database")],
  };
  return path.length ? null : (root[driver] ?? null);
}

/** The simulated scripts have no strings with separators. */
export const statementsOf = (driver: DbDriver, script: string) =>
  script.split(driver === "redis" ? "\n" : ";").map((s) => s.trim()).filter(Boolean);
export function statementAt(driver: DbDriver, script: string, offset: number): [number, number] | null {
  let best: [number, number] | null = null;
  let at = 0;
  for (const piece of script.split(driver === "redis" ? "\n" : ";")) {
    const from = at + piece.length - piece.trimStart().length;
    if (piece.trim() && (from <= offset || !best)) best = [from, from + piece.trim().length];
    at += piece.length + 1;
    if (best && best[1] >= offset) break;
  }
  return best;
}

export interface Result {
  columns: ResultColumn[];
  rows: (string | null)[][];
}
const text = (name: string, dbType = "string"): ResultColumn => ({ name, dbType, kind: "text" });
/** `null`: the statement is SQL and the simulated table answers it. */
export function resultOf(driver: DbDriver, statement: string): Result | null {
  if (driver === "mongodb") {
    const columns: ResultColumn[] = [text("_id", "objectId"), text("customer"), text("status"), { name: "total", dbType: "decimal", kind: "decimal" }, { name: "address", dbType: "object", kind: "json" }, { name: "items", dbType: "array", kind: "json" }];
    const rows = Array.from({ length: 60 }, (_, i) => {
      const [, customer, status, total] = order(i);
      return [`6743f0a1c25b9e0012${(0xa41f00 + i).toString(16)}`, customer, status, total, `{"city":"${i % 2 ? "Curitiba" : "Recife"}","zip":"${80_010_000 + i}"}`, `[{"sku":"A-${100 + i}","quantity":${1 + (i % 3)}}]`];
    });
    return { columns, rows };
  }
  if (driver !== "redis") return null;
  const command = statement.split(/\s/)[0].toUpperCase();
  if (command === "HGETALL") return { columns: [text("field"), text("value")], rows: [["customer", "1042"], ["currency", "BRL"], ["items", "3"], ["total", "129.90"], ["updated_at", "2026-11-18T14:31:02Z"]] };
  if (command === "ZRANGE") return { columns: [text("member"), text("score")], rows: [["ana", "1840"], ["caio", "1522.5"], ["lia", "990"]] };
  if (command === "LRANGE" || command === "SSCAN") return { columns: [text("result")], rows: [["ana"], ["caio"], ["lia"]] };
  return { columns: [text("result")], rows: [["OK"]] };
}
