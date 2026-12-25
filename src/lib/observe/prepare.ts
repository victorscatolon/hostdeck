/** From a saved widget to what is asked, or to why nothing is asked yet. */
import type { DashboardVariable } from "@/ipc/bindings/DashboardVariable";
import type { ObserveQuery } from "@/ipc/bindings/ObserveQuery";
import type { QueryRequest } from "@/ipc/bindings/QueryRequest";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { Widget } from "@/ipc/bindings/Widget";
import { useEntities } from "@/stores/entities";
import { LIMITS } from "./explore";
import { capabilitiesFor } from "./explore-query";
import { rangeOf } from "./refresh";
import { sourceName } from "./sources";
import { dialectOf, expandQuery, VariableError, type VariableProblem } from "./variables";

const MAX_POINTS = 300;
/** What New Relic and SigNoz measure of one service. */
export const SERVICE_PRESETS: ReadonlySet<string> = new Set(["latency", "throughput", "errorRate"]);
export type Prepared =
  | { ok: true; source: SourceRef; query: ObserveQuery }
  | { ok: false; reason: "noSource" | "review" | "noQuery" | "noDataSource" | "noService" }
  | { ok: false; reason: "variable"; problem: VariableProblem };

/** Call after the capabilities are loaded. */
export function prepareWidget(widget: Pick<Widget, "source" | "query" | "needsReview">, variables: readonly DashboardVariable[]): Prepared {
  const { source, query } = widget;
  if (!source || sourceName(source) === null) return { ok: false, reason: "noSource" };
  if (widget.needsReview && query.expression.trim()) return { ok: false, reason: "review" };
  const entities = useEntities();
  const kind = source.type === "source" ? entities.sourceById.get(source.sourceId)?.kind : undefined;
  // An address that answers one JSON value has nothing to choose.
  if (query.signal === "metrics" && kind !== "httpJson" && !query.expression.trim() && !query.preset) return { ok: false, reason: "noQuery" };
  if (kind === "grafana" && query.signal !== "alerts" && !query.dataSource) return { ok: false, reason: "noDataSource" };
  const driver = source.type === "database" ? entities.dbById.get(source.connectionId)?.driver : undefined;
  try {
    const expanded = expandQuery(query, variables, dialectOf(capabilitiesFor(source)?.languages[query.signal] ?? null, driver));
    if (!query.expression.trim() && SERVICE_PRESETS.has(query.preset) && !expanded.filters.service.trim()) return { ok: false, reason: "noService" };
    return { ok: true, source, query: expanded };
  } catch (e) {
    if (e instanceof VariableError) return { ok: false, reason: "variable", problem: e.problem };
    throw e;
  }
}
export const requestOf = (p: Extract<Prepared, { ok: true }>, minutes: number): QueryRequest => ({ source: p.source, query: p.query, range: rangeOf(minutes), maxPoints: MAX_POINTS, limit: LIMITS[p.query.signal] });
