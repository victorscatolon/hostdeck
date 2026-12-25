/**
 * Variables of a dashboard: `$name` or `${name}` in expressions and filters. What is written depends on the place:
 *
 * - filters: the value as it is, because each connector escapes it;
 * - inside quotes: the value with the quotes and backslashes escaped as the language does;
 * - outside quotes: only a simple word (letters, digits and `_ . : -`), so a value never becomes a piece of the query.
 *
 * A name that is not a variable stays as written: Grafana macros and `$1` of SQL also start with a dollar.
 */
import type { DashboardVariable } from "@/ipc/bindings/DashboardVariable";
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import type { ObserveQuery } from "@/ipc/bindings/ObserveQuery";

export interface Dialect {
  /** Quotes inside a text: doubled (SQL), with a backslash, both (MySQL), or refused when the language is not known. */
  escape: "double" | "backslash" | "both" | "refuse";
  /** Quotes that take the text as it is, so they cannot contain themselves. */
  raw: string;
  lineComments: string[];
  blockComments: boolean;
}
const SLASHED: Dialect = { escape: "backslash", raw: "`", lineComments: ["#"], blockComments: false };
const DIALECTS: Record<string, Dialect> = {
  PromQL: SLASHED,
  LogQL: SLASHED,
  NRQL: { escape: "backslash", raw: "`", lineComments: ["--", "//"], blockComments: true },
  KQL: { escape: "backslash", raw: "", lineComments: ["//"], blockComments: false },
  // A quote inside a text has no documented escape there.
  CloudWatch: { escape: "refuse", raw: "`", lineComments: ["#"], blockComments: false },
  "Logs Insights": { escape: "refuse", raw: "`", lineComments: ["#"], blockComments: false },
};
const UNKNOWN: Dialect = { escape: "refuse", raw: "`", lineComments: [], blockComments: false };

/** One of the `languages` of the capabilities; a database also needs its driver. */
export function dialectOf(language: string | null, driver?: DbDriver): Dialect {
  if (language !== "SQL") return DIALECTS[language ?? ""] ?? UNKNOWN;
  const both = driver === "mysql" || driver === "clickhouse";
  return { escape: both ? "both" : "double", raw: "", lineComments: driver === "mysql" ? ["--", "#"] : ["--"], blockComments: true };
}

export type VariableProblem = { name: string; reason: "empty" | "notWord" | "quote" };
export class VariableError extends Error {
  constructor(readonly problem: VariableProblem) {
    super(`${problem.name}: ${problem.reason}`);
  }
}

export const VARIABLE_NAME = /^[A-Za-z_]\w*$/;
const REFERENCE = /^\$(?:\{([A-Za-z_]\w*)\}|([A-Za-z_]\w*))/;
const isWord = (v: string) => /^[\p{L}\p{N}_.:-]+$/u.test(v) && !v.includes("--");

function inQuotes(name: string, value: string, quote: string, dialect: Dialect, slashed: boolean): string {
  const refuse = (): never => {
    throw new VariableError({ name, reason: "quote" });
  };
  if (/[\0\r\n]/.test(value)) refuse();
  if (dialect.raw.includes(quote)) return value.includes(quote) ? refuse() : value;
  if (dialect.escape === "refuse") return value.includes(quote) || value.includes("\\") ? refuse() : value;
  const escape = slashed && dialect.escape === "double" ? "both" : dialect.escape;
  if (escape === "double") return value.replaceAll(quote, quote + quote);
  const doubled = value.replaceAll("\\", "\\\\");
  return escape === "both" ? doubled.replaceAll(quote, quote + quote) : doubled.replaceAll(quote, `\\${quote}`);
}

export function expandExpression(text: string, variables: readonly DashboardVariable[], dialect: Dialect): string {
  const values = new Map(variables.map((v) => [v.name, v.value]));
  if (!values.size || !text.includes("$")) return text;
  let out = "";
  let quote = "";
  /** The open text takes backslashes, like `E'...'` of PostgreSQL. */
  let slashed = false;
  let i = 0;
  while (i < text.length) {
    const c = text[i];
    const found = c === "$" ? REFERENCE.exec(text.slice(i, i + 200)) : null;
    const name = found?.[1] ?? found?.[2];
    if (found && name && values.has(name)) {
      const value = values.get(name)!;
      if (quote) out += inQuotes(name, value, quote, dialect, slashed);
      else if (!value) throw new VariableError({ name, reason: "empty" });
      else if (!isWord(value)) throw new VariableError({ name, reason: "notWord" });
      else out += value;
      i += found[0].length;
      continue;
    }
    if (quote) {
      const raw = dialect.raw.includes(quote);
      if (c === "\\" && !raw && (slashed || dialect.escape !== "double")) {
        out += text.slice(i, i + 2);
        i += 2;
        continue;
      }
      if (c === quote && text[i + 1] === quote && (dialect.escape === "double" || dialect.escape === "both")) {
        out += c + c;
        i += 2;
        continue;
      }
      if (c === quote) quote = "";
    } else {
      const line = dialect.lineComments.find((m) => text.startsWith(m, i));
      const block = dialect.blockComments && text.startsWith("/*", i);
      if (line !== undefined || block) {
        const end = block ? text.indexOf("*/", i + 2) : text.indexOf("\n", i);
        const stop = end < 0 ? text.length : block ? end + 2 : end;
        out += text.slice(i, stop);
        i = stop;
        continue;
      }
      if (c === "'" || c === '"' || c === "`") {
        quote = c;
        slashed = /(^|\W)[eE]$/.test(text.slice(Math.max(0, i - 2), i));
      }
    }
    out += c;
    i++;
  }
  return out;
}

/** For what is only shown or goes as data. */
export const expandText = (text: string, variables: readonly DashboardVariable[]) =>
  text.replace(/\$(?:\{([A-Za-z_]\w*)\}|([A-Za-z_]\w*))/g, (all, a?: string, b?: string) => variables.find((v) => v.name === (a ?? b))?.value ?? all);

/** Throws `VariableError` when a value does not fit in its place. */
export function expandQuery(query: ObserveQuery, variables: readonly DashboardVariable[], dialect: Dialect): ObserveQuery {
  const f = query.filters;
  return {
    ...query,
    expression: expandExpression(query.expression, variables, dialect),
    filters: { ...f, service: expandText(f.service, variables), environment: expandText(f.environment, variables), text: expandText(f.text, variables), traceId: expandText(f.traceId, variables) },
  };
}
