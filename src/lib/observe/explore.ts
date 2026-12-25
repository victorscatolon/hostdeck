/** Pure part of the investigation: periods, queries, the tree of spans and what joins one signal to another. */
import { i18n } from "@/i18n";
import type { AllCapabilities } from "@/ipc/bindings/AllCapabilities";
import type { Capabilities } from "@/ipc/bindings/Capabilities";
import type { Environment } from "@/ipc/bindings/Environment";
import type { LogLine } from "@/ipc/bindings/LogLine";
import type { ObserveQuery } from "@/ipc/bindings/ObserveQuery";
import type { QueryResult } from "@/ipc/bindings/QueryResult";
import type { ServiceLink } from "@/ipc/bindings/ServiceLink";
import type { Signal } from "@/ipc/bindings/Signal";
import type { SourceKind } from "@/ipc/bindings/SourceKind";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { Span } from "@/ipc/bindings/Span";
import type { TimeRange } from "@/ipc/bindings/TimeRange";
import type { WidgetKind } from "@/ipc/bindings/WidgetKind";
import { kindsFor } from "./widgets";

const MINUTE = 60_000;
export const DEFAULT_MINUTES = 60;
/** Rows asked for. Logs come in much larger numbers than groups or traces. */
export const LIMITS: Record<Signal, number> = { metrics: 500, logs: 2000, errors: 200, traces: 200, alerts: 500 };

export const around = (fromMs: number, toMs: number, minutes: number): TimeRange => ({
  fromMs: Math.max(0, Math.floor(fromMs - minutes * MINUTE)),
  toMs: Math.ceil(toMs + minutes * MINUTE),
});

/** Addresses come from the sources: anything but a web page is refused. */
export function webUrl(url: string | null | undefined): string | null {
  if (!url || !URL.canParse(url)) return null;
  const parsed = new URL(url);
  return parsed.protocol === "https:" || parsed.protocol === "http:" ? parsed.href : null;
}

/** The sources write the environment as they like. */
export function environmentOf(text: string): Environment {
  const name = text.trim().toLowerCase();
  if (/^(prod|production|prd|live)$/.test(name)) return "production";
  if (/^(staging|stage|stg|hml|homolog|uat)$/.test(name)) return "staging";
  return /^(dev|development|local)$/.test(name) ? "dev" : "none";
}

export function capabilitiesOf(all: AllCapabilities, ref: SourceRef | null, kind: SourceKind | undefined): Capabilities | null {
  if (!ref) return null;
  if (ref.type === "host") return all.host;
  if (ref.type === "database") return all.database;
  return (kind && all.sources[kind]) ?? null;
}

/** What is typed in the bar. The expression is kept while the filters are in use, and the other way round. */
export interface Draft extends ObserveQuery {
  advanced: boolean;
}
export const toDraft = (query: ObserveQuery): Draft => ({ ...query, filters: { ...query.filters }, advanced: !!query.expression.trim() });
/** Only what counts for the signal goes out: an expression replaces the filters. */
export function toQuery(draft: Draft): ObserveQuery {
  const { signal, preset, dataSource, filters } = draft;
  const expression = draft.advanced ? draft.expression.trim() : "";
  const text = { service: filters.service.trim(), environment: filters.environment.trim(), text: filters.text.trim(), traceId: filters.traceId.trim() };
  return {
    signal,
    expression,
    preset: signal === "metrics" && !expression ? preset : "",
    dataSource,
    filters: expression ? { service: "", environment: "", text: "", onlyErrors: false, traceId: "" } : { ...text, onlyErrors: filters.onlyErrors },
  };
}
/** What is missing before asking; `null` when it can run. */
export function missingIn(query: ObserveQuery, needsDataSource: boolean): "expression" | "dataSource" | null {
  if (needsDataSource && query.signal !== "alerts" && !query.dataSource) return "dataSource";
  return query.signal === "metrics" && !query.expression && !query.preset ? "expression" : null;
}
export const sizeOf = (r: QueryResult): number => {
  if (r.type === "logs") return r.lines.length;
  if (r.type === "errors") return r.groups.length;
  if (r.type === "traces") return r.traces.length;
  if (r.type === "alerts") return r.alerts.length;
  return r.type === "table" ? r.rows.length : r.series.length;
};

// Trace

export interface SpanNode {
  span: Span;
  /** Position in the trace, because ids may repeat. */
  key: number;
  depth: number;
  children: SpanNode[];
  /** Its parent did not come with the trace. */
  orphan: boolean;
  /** Errors in the spans below it. */
  errorsBelow: number;
}
/** No span is lost: one without a known parent, or inside a cycle, becomes a root. */
export function spanTree(spans: readonly Span[]): SpanNode[] {
  const nodes = spans.map((span, key): SpanNode => ({ span, key, depth: 0, children: [], orphan: false, errorsBelow: 0 }));
  const byId = new Map<string, SpanNode>();
  for (const n of nodes) if (!byId.has(n.span.id)) byId.set(n.span.id, n);
  const byStart = (a: SpanNode, b: SpanNode) => a.span.startMs - b.span.startMs || a.key - b.key;
  const childrenOf = new Map<SpanNode, SpanNode[]>();
  const roots: SpanNode[] = [];
  for (const n of nodes) {
    const parent = n.span.parentId ? byId.get(n.span.parentId) : undefined;
    if (parent && parent !== n) {
      const siblings = childrenOf.get(parent);
      if (siblings) siblings.push(n);
      else childrenOf.set(parent, [n]);
    } else {
      n.orphan = !!n.span.parentId;
      roots.push(n);
    }
  }
  const seen = new Set<SpanNode>();
  // A stack instead of recursion: a trace may be thousands of spans deep.
  const grow = (root: SpanNode) => {
    const order: SpanNode[] = [];
    const stack = [root];
    seen.add(root);
    while (stack.length) {
      const n = stack.pop()!;
      order.push(n);
      for (const c of (childrenOf.get(n) ?? []).sort(byStart)) {
        if (seen.has(c)) continue;
        seen.add(c);
        c.depth = n.depth + 1;
        n.children.push(c);
        stack.push(c);
      }
    }
    for (const n of order.reverse()) for (const c of n.children) n.errorsBelow += c.errorsBelow + (c.span.error ? 1 : 0);
  };
  roots.forEach(grow);
  for (const n of [...nodes].sort(byStart)) {
    if (seen.has(n)) continue;
    n.orphan = true;
    roots.push(n);
    grow(n);
  }
  return roots.sort(byStart);
}
/** In reading order, without what is under a collapsed span. */
export function visibleSpans(roots: readonly SpanNode[], collapsed: ReadonlySet<number>): SpanNode[] {
  const out: SpanNode[] = [];
  const stack = [...roots].reverse();
  while (stack.length) {
    const n = stack.pop()!;
    out.push(n);
    if (!collapsed.has(n.key)) for (let i = n.children.length - 1; i >= 0; i--) stack.push(n.children[i]);
  }
  return out;
}
export function traceBounds(spans: readonly Span[]): { start: number; duration: number } {
  let start = Infinity;
  let end = -Infinity;
  for (const s of spans) {
    start = Math.min(start, s.startMs);
    end = Math.max(end, s.startMs + s.durationMs);
  }
  return spans.length ? { start, duration: Math.max(end - start, 0) } : { start: 0, duration: 0 };
}
/** Fractions of the width. */
export function spanPlace(span: Span, bounds: { start: number; duration: number }): { left: number; width: number } {
  if (bounds.duration <= 0) return { left: 0, width: 1 };
  const left = Math.min(1, Math.max(0, (span.startMs - bounds.start) / bounds.duration));
  return { left, width: Math.min(1 - left, Math.max(0, span.durationMs / bounds.duration)) };
}
/** Short text of a duration, down to the microsecond. */
export function spanTime(ms: number): string {
  if (ms > 0 && ms < 1) return `${Math.max(1, Math.round(ms * 1000))} µs`;
  const short = (n: number) => n.toLocaleString(i18n.global.locale.value, { maximumSignificantDigits: 3 });
  if (ms < 999.5) return `${short(ms)} ms`;
  const s = ms / 1000;
  if (s < 59.95) return `${short(s)} s`;
  const total = Math.round(s);
  return `${Math.floor(total / 60)} min ${total % 60} s`;
}

// Logs of a trace

/** A source may ignore the filter by trace, so its answer only counts when the lines carry the id. */
export function isExact(lines: readonly LogLine[], traceId: string): boolean {
  const id = traceId.toLowerCase();
  if (!id || !lines.length) return false;
  return lines.every((l) => l.traceId?.toLowerCase() === id || l.message.toLowerCase().includes(id) || Object.values(l.attributes).some((v) => v.toLowerCase().includes(id)));
}
/** A key per line that stays the same when more lines arrive. */
export function logKeys(lines: readonly LogLine[]): string[] {
  const seen = new Map<string, number>();
  return lines.map((l) => {
    const key = `${l.atMs}|${l.service ?? ""}|${l.message}`;
    const n = seen.get(key) ?? 0;
    seen.set(key, n + 1);
    return n ? `${key}#${n}` : key;
  });
}

// Applications

const matchesService = (l: ServiceLink, service: string) => l.service === service || l.name === service;
/** `service` is the id of the application, or the name that comes in the errors and spans. */
export function findLink(links: readonly ServiceLink[], source: SourceRef | null, service: string, environment = ""): ServiceLink | null {
  if (source?.type !== "source" || !service) return null;
  const found = links.filter((l) => l.sourceId === source.sourceId && matchesService(l, service));
  return found.find((l) => l.environment === environment) ?? (environment ? (found.find((l) => !l.environment) ?? null) : (found[0] ?? null));
}

// Widgets

/** The kinds that can draw this answer. */
export const widgetKinds = (signal: Signal, result: QueryResult["type"] | null): WidgetKind[] =>
  result === "table" ? ["table", "number", "series"] : kindsFor([result === "series" ? "metrics" : signal]);
