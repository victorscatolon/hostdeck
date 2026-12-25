/** Validation of what comes from a saved workspace. */
import type { ObserveQuery } from "@/ipc/bindings/ObserveQuery";
import type { Signal } from "@/ipc/bindings/Signal";
import type { SourceRef } from "@/ipc/bindings/SourceRef";

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === "object" && v !== null && !Array.isArray(v);
const text = (v: unknown) => (typeof v === "string" ? v : "");

export const SIGNALS = ["metrics", "logs", "errors", "traces", "alerts"] as const satisfies readonly Signal[];

export function parseSourceRef(v: unknown): SourceRef | null {
  if (!isObj(v)) return null;
  if (v.type === "source" && text(v.sourceId)) return { type: "source", sourceId: text(v.sourceId) };
  if (v.type === "host" && text(v.hostId)) return { type: "host", hostId: text(v.hostId) };
  if (v.type === "database" && text(v.connectionId)) return { type: "database", connectionId: text(v.connectionId) };
  return null;
}

export const newQuery = (signal: Signal = "metrics"): ObserveQuery => ({
  signal,
  expression: "",
  preset: "",
  dataSource: "",
  filters: { service: "", environment: "", text: "", onlyErrors: false, traceId: "" },
});

export function parseObserveQuery(v: unknown): ObserveQuery | undefined {
  if (!isObj(v)) return undefined;
  const f = isObj(v.filters) ? v.filters : {};
  return {
    signal: SIGNALS.find((s) => s === v.signal) ?? "logs",
    expression: text(v.expression),
    preset: text(v.preset),
    dataSource: text(v.dataSource),
    filters: { service: text(f.service), environment: text(f.environment), text: text(f.text), onlyErrors: f.onlyErrors === true, traceId: text(f.traceId) },
  };
}
