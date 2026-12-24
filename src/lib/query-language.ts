/** Language of the query editor for each database. */
import { completeFromList, type CompletionContext } from "@codemirror/autocomplete";
import { javascript, javascriptLanguage } from "@codemirror/lang-javascript";
import { MSSQL, MySQL, PLSQL, PostgreSQL, sql, SQLDialect, SQLite, StandardSQL } from "@codemirror/lang-sql";
import { StreamLanguage } from "@codemirror/language";
import type { Extension } from "@codemirror/state";
import type { CompletionTable } from "@/ipc/bindings/CompletionTable";
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import { completionSchema } from "@/lib/sql";

const ClickHouse = SQLDialect.define({
  backslashEscapes: true,
  hashComments: true,
  identifierQuotes: '`"',
  keywords: `${StandardSQL.spec.keywords ?? ""} alter anti any array asof attach cluster codec database databases describe detach engine explain final format global ilike index kill limit materialized mutation offset optimize partition prewhere primary query replace sample semi settings show system table tables temporary to totals truncate ttl use view`,
  types: "array bool date date32 datetime datetime64 decimal decimal128 decimal256 decimal32 decimal64 enum enum16 enum8 fixedstring float32 float64 int128 int16 int256 int32 int64 int8 ipv4 ipv6 json lowcardinality map nested nullable string tuple uint128 uint16 uint256 uint32 uint64 uint8 uuid variant",
});
const DIALECTS = { mysql: MySQL, postgres: PostgreSQL, sqlite: SQLite, sqlserver: MSSQL, oracle: PLSQL, clickhouse: ClickHouse };

const COLLECTION = ["find", "findOne", "aggregate", "countDocuments", "distinct", "insertOne", "insertMany", "updateOne", "updateMany", "replaceOne", "deleteOne", "deleteMany", "getIndexes", "createIndex", "dropIndex", "stats", "drop"];
const DATABASE = ["getCollection", "getSiblingDB", "getCollectionNames", "createCollection", "runCommand", "stats"];
const word = (label: string, type: string) => ({ label, type });

function mongo(tables: CompletionTable[]): Extension {
  // Only names that JavaScript accepts after the dot.
  const names = tables.map((t) => t.name).filter((n) => /^[A-Za-z_$][\w$]*$/.test(n));
  const root = completeFromList([...names.map((n) => word(n, "variable")), ...DATABASE.map((n) => word(n, "function"))]);
  const methods = completeFromList(COLLECTION.map((n) => word(n, "function")));
  const complete = (c: CompletionContext) => {
    const before = c.matchBefore(/\bdb\.[\w$.]*/)?.text;
    if (!before) return null;
    return before.split(".").length === 2 ? root(c) : methods(c);
  };
  return [javascript(), javascriptLanguage.data.of({ autocomplete: complete })];
}

/** One command per line, with its name first. */
const redis = StreamLanguage.define<{ start: boolean }>({
  name: "redis",
  startState: () => ({ start: true }),
  token(stream, state) {
    if (stream.sol()) state.start = true;
    if (stream.eatSpace()) return null;
    if (state.start && stream.match(/^#.*/)) return "comment";
    if (state.start) {
      state.start = false;
      stream.match(/^\S+/);
      return "keyword";
    }
    if (stream.match(/^"(?:[^"\\]|\\.)*"?/) || stream.match(/^'(?:[^'\\]|\\.)*'?/)) return "string";
    if (stream.match(/^-?\d+(?:\.\d+)?(?=\s|$)/)) return "number";
    stream.match(/^\S+/);
    return null;
  },
  languageData: { commentTokens: { line: "#" } },
});

export function queryLanguage(driver: DbDriver, tables: CompletionTable[], defaultSchema: string | null): Extension {
  if (driver === "mongodb") return mongo(tables);
  if (driver === "redis") return redis;
  return sql({ dialect: DIALECTS[driver], schema: completionSchema(tables), defaultSchema: defaultSchema ?? undefined, upperCaseKeywords: true });
}
