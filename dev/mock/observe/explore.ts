/** An incident in `middleware-core`: errors, a trace, its logs and what the palette finds. */
import type { ErrorDetail } from "@/ipc/bindings/ErrorDetail";
import type { ErrorGroup } from "@/ipc/bindings/ErrorGroup";
import type { FoundResource } from "@/ipc/bindings/FoundResource";
import type { HostSummary } from "@/ipc/bindings/HostSummary";
import type { LogLevel } from "@/ipc/bindings/LogLevel";
import type { LogLine } from "@/ipc/bindings/LogLine";
import type { QueryRequest } from "@/ipc/bindings/QueryRequest";
import type { QueryResult } from "@/ipc/bindings/QueryResult";
import type { SearchResult } from "@/ipc/bindings/SearchResult";
import type { Series } from "@/ipc/bindings/Series";
import type { ServiceOverview } from "@/ipc/bindings/ServiceOverview";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { Span } from "@/ipc/bindings/Span";
import type { TimeRange } from "@/ipc/bindings/TimeRange";
import type { Trace } from "@/ipc/bindings/Trace";
import type { TraceSummary } from "@/ipc/bindings/TraceSummary";
import type { Unit } from "@/ipc/bindings/Unit";
import type { Commands, ObserveContext } from "./index";

const MINUTE = 60_000;
const start = Date.now();
const TRACE = "7c1f4b0e9a2d43d58e6b1f20c9a7e314";
const INCIDENT = start - 7 * MINUTE;
const FAILING = "src-gcp";
/** Tools where the lines carry the trace id. */
const LINKED = ["src-newrelic", "src-signoz"];
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
/** Same numbers on every load, for the screenshots. */
const noise = (n: number) => {
  const x = Math.sin(n * 12.9898) * 43_758.5453;
  return x - Math.floor(x);
};
const idOf = (s: SourceRef) => (s.type === "source" ? s.sourceId : s.type === "host" ? s.hostId : s.connectionId);

const GROUPS: ErrorGroup[] = [
  { id: "g-timeout", kind: "PaymentGatewayTimeout", message: "POST https://payments.example.com/v2/charges timed out after 5000 ms (attempt 3 of 3)", service: "middleware-core", count: 1284, firstMs: start - 52 * MINUTE, lastMs: INCIDENT },
  { id: "g-deadlock", kind: "QueryException", message: "SQLSTATE[40P01]: Deadlock detected: process 8812 waits for ShareLock on transaction 99120; blocked by process 8807", service: "middleware-core", count: 37, firstMs: start - 31 * MINUTE, lastMs: start - 12 * MINUTE },
  { id: "g-null", kind: "TypeError", message: "Cannot read properties of undefined (reading 'currency')", service: "checkout-web", count: 9, firstMs: start - 180 * MINUTE, lastMs: start - 40 * MINUTE },
  { id: "g-html", kind: "ValidationError", message: "<img src=x onerror=alert(1)> is not a valid coupon", service: "middleware-core", count: 1, firstMs: start - 22 * MINUTE, lastMs: start - 22 * MINUTE },
];
const STACK = `PaymentGatewayTimeout: POST https://payments.example.com/v2/charges timed out after 5000 ms (attempt 3 of 3)
    at PaymentGateway.charge (/app/src/payments/gateway.ts:118:13)
    at async ChargeOrder.handle (/app/src/orders/charge-order.ts:64:22)
    at async Pipeline.run (/app/src/core/pipeline.ts:31:9)
    at async CheckoutController.confirm (/app/src/http/checkout-controller.ts:87:5)
    at async /app/node_modules/@core/http/router.js:212:20`;

function span(id: string, parentId: string | null, service: string, name: string, at: number, durationMs: number, more: Partial<Span> = {}): Span {
  return { id, parentId, service, name, startMs: INCIDENT + at, durationMs, error: false, attributes: {}, ...more };
}
const SPANS: Span[] = [
  span("a1", null, "checkout-web", "POST /checkout/confirm", 0, 5412.4, { error: true, attributes: { "http.request.method": "POST", "http.response.status_code": "502", "url.path": "/checkout/confirm", "user_agent.original": "Mozilla/5.0" } }),
  span("b1", "a1", "middleware-core", "CheckoutController.confirm", 6.2, 5398.1, { error: true, attributes: { "deployment.environment": "production", "host.name": "web-01", "service.version": "2026.11.3" } }),
  span("c1", "b1", "middleware-core", "auth.verify", 8.1, 3.42, { attributes: { "enduser.id": "u-20931" } }),
  span("c2", "b1", "redis", "GET cart:20931", 12.4, 0.38, { attributes: { "db.system": "redis" } }),
  span("c3", "b1", "middleware-core", "ChargeOrder.handle", 15.2, 5380.3, { error: true }),
  span("d1", "c3", "postgres", "SELECT orders", 17.9, 12.7, { attributes: { "db.system": "postgresql", "db.query.text": "SELECT * FROM orders WHERE id = $1 FOR UPDATE" } }),
  span("d2", "c3", "postgres", "SELECT order_items", 32.1, 4.9),
  span("d3", "c3", "payments-api", "POST /v2/charges", 40.5, 1700.2, { error: true, attributes: { "error.type": "timeout", attempt: "1" } }),
  span("d4", "c3", "payments-api", "POST /v2/charges", 1790.8, 1702.9, { error: true, attributes: { "error.type": "timeout", attempt: "2" } }),
  span("d5", "c3", "payments-api", "POST /v2/charges", 3640.1, 1700.6, { error: true, attributes: { "error.type": "timeout", attempt: "3" } }),
  span("d6", "c3", "postgres", "UPDATE orders", 5349.4, 21.3),
  span("c4", "b1", "rabbitmq", "publish order.failed", 5397.2, 2.6, { attributes: { "messaging.destination.name": "order.failed" } }),
  span("z1", "lost", "mailer", "send order-failed", 5404.8, 6.1),
];
const trace = (traceId: string): Trace => ({ traceId, spans: SPANS, truncated: false, url: "https://one.newrelic.com/distributed-tracing/example" });
const TRACES: TraceSummary[] = [
  { traceId: TRACE, name: "POST /checkout/confirm", service: "checkout-web", startMs: INCIDENT, durationMs: 5412.4, error: true, spans: SPANS.length },
  ...Array.from({ length: 60 }, (_, i): TraceSummary => ({
    traceId: `${i.toString(16).padStart(4, "0")}${TRACE.slice(4)}`,
    name: ["GET /products", "GET /cart", "POST /checkout/confirm", "GET /orders/{id}"][i % 4],
    service: i % 3 ? "middleware-core" : "checkout-web",
    startMs: start - (8 + i * 0.7) * MINUTE,
    durationMs: 18 + noise(i) * (i % 4 === 2 ? 1900 : 240),
    error: noise(i + 90) > 0.86,
    spans: 4 + Math.floor(noise(i + 7) * 40),
  })),
];

const TRACE_LINES: [at: number, level: LogLevel, message: string][] = [
  [7, "info", "checkout confirm started order=ord_88213 cart=20931"],
  [16, "debug", "charging order=ord_88213 amount=249.90 currency=BRL"],
  [1741, "warn", "payment gateway timed out, retrying attempt=1 wait=50ms"],
  [3494, "warn", "payment gateway timed out, retrying attempt=2 wait=146ms"],
  [5341, "error", "PaymentGatewayTimeout: POST https://payments.example.com/v2/charges timed out after 5000 ms (attempt 3 of 3)"],
  [5397, "error", "checkout failed order=ord_88213 status=502 duration=5398ms"],
];
const line = (atMs: number, level: LogLevel | null, message: string, service: string | null, traceId: string | null = null): LogLine => ({ atMs, level, message, service, traceId, attributes: { "host.name": "web-01", ...(traceId && { "span.id": "b1", "deployment.environment": "production" }) } });
const CHATTER = ["GET /health 200 1ms", "GET /products?page=2 200 34ms", "cache hit key=catalog:v12", "worker picked job=SendReceipt id=job_4411", "POST /cart 201 21ms", "slow query 812ms: SELECT count(*) FROM orders WHERE created_at > $1", "retrying connection to rabbitmq"];
function logs(r: QueryRequest): LogLine[] {
  const source = idOf(r.source);
  const { filters } = r.query;
  const linked = LINKED.includes(source);
  const service = filters.service || (r.source.type === "host" ? "nginx.service" : "middleware-core");
  if (filters.traceId) return linked && filters.traceId === TRACE ? TRACE_LINES.map(([at, level, message]) => line(INCIDENT + at, level, message, "middleware-core", TRACE)).reverse() : [];
  const span = r.range.toMs - r.range.fromMs;
  const count = Math.min(r.limit, Math.ceil(span / 1500));
  const lines = Array.from({ length: count }, (_, i) => {
    const n = Math.floor(noise(i) * CHATTER.length);
    const level: LogLevel = n === 5 ? "warn" : n === 6 ? "error" : "info";
    return line(Math.round(r.range.toMs - (i * span) / count - noise(i + 3) * 400), level, CHATTER[n], service);
  });
  lines.push(...TRACE_LINES.map(([at, level, message]) => line(INCIDENT + at, level, message, "middleware-core", linked ? TRACE : null)));
  const text = filters.text.toLowerCase();
  return lines
    .filter((l) => l.atMs >= r.range.fromMs && l.atMs <= r.range.toMs && (!text || l.message.toLowerCase().includes(text)) && (!filters.onlyErrors || l.level === "error"))
    .sort((a, b) => b.atMs - a.atMs)
    .slice(0, r.limit);
}
const matches = (service: string | null, r: QueryRequest) => !r.query.filters.service || service === r.query.filters.service;
function answer(r: QueryRequest): QueryResult | null {
  const { signal, filters } = r.query;
  const text = filters.text.toLowerCase();
  if (signal === "logs") return { type: "logs", lines: logs(r) };
  if (signal === "errors") return { type: "errors", groups: GROUPS.filter((g) => matches(g.service, r) && `${g.kind} ${g.message}`.toLowerCase().includes(text)) };
  if (signal === "traces") return { type: "traces", traces: TRACES.filter((x) => (matches(x.service, r) || x.traceId === TRACE) && (!filters.onlyErrors || x.error) && x.name.toLowerCase().includes(text)) };
  return null;
}
function detail(id: string): ErrorDetail | undefined {
  const g = GROUPS.find((x) => x.id === id);
  if (!g) return undefined;
  const main = id === "g-timeout";
  return {
    atMs: g.lastMs!, kind: g.kind, message: g.message, service: g.service, stack: main ? STACK : id === "g-html" ? null : `${g.kind}: ${g.message}\n    at Order.save (/app/src/orders/order.ts:41:7)`, traceId: main ? TRACE : null,
    attributes: { "service.version": "2026.11.3", "deployment.environment": "production", "host.name": "web-01", "http.route": "/checkout/confirm", "http.response.status_code": "502", "order.id": "ord_88213", ...(main && { "url.full": "https://payments.example.com/v2/charges" }) },
    url: "https://one.newrelic.com/errors-inbox/example",
  };
}

function series(name: string, unit: Unit, range: TimeRange, maxPoints: number, value: (at: number, i: number) => number): Series {
  const n = Math.min(maxPoints, 90);
  const step = (range.toMs - range.fromMs) / n;
  return { name, labels: {}, unit, points: Array.from({ length: n }, (_, i): [number, number] => [Math.round(range.fromMs + i * step), value(range.fromMs + i * step, i)]) };
}
/** Grows towards the incident. */
const bump = (at: number) => Math.exp(-(((at - INCIDENT) / (9 * MINUTE)) ** 2));
const overview = (range: TimeRange, points: number): ServiceOverview => ({
  latency: [series("p50", "milliseconds", range, points, (at, i) => 42 + noise(i) * 9 + bump(at) * 160), series("p95", "milliseconds", range, points, (at, i) => 180 + noise(i + 40) * 45 + bump(at) * 2100)],
  throughput: [series("requests", "perMinute", range, points, (at, i) => 820 + noise(i + 11) * 120 - bump(at) * 240)],
  errorRate: [series("errors", "percent", range, points, (at, i) => 0.3 + noise(i + 5) * 0.4 + bump(at) * 11)],
  url: "https://one.newrelic.com/apm/example",
});

const saved = (sourceId: string): SourceRef => ({ type: "source", sourceId });
const FOUND: FoundResource[] = [
  { source: saved("src-newrelic"), sourceName: "", sourceKind: "newRelic", resource: { id: "middleware-core", name: "middleware-core", kind: "application", detail: "account 1234567", environment: "production", url: "https://one.newrelic.com/apm/example" } },
  { source: saved("src-signoz"), sourceName: "", sourceKind: "signoz", resource: { id: "middleware-core", name: "middleware-core", kind: "application", detail: "", environment: "staging", url: null } },
  { source: saved("src-newrelic"), sourceName: "", sourceKind: "newRelic", resource: { id: "checkout-web", name: "checkout-web", kind: "application", detail: "account 1234567", environment: "production", url: null } },
  { source: saved("src-grafana"), sourceName: "", sourceKind: "grafana", resource: { id: "mw-core", name: "middleware-core", kind: "dashboard", detail: "Services", environment: "", url: "https://grafana.example.com/d/mw-core" } },
  { source: { type: "host", hostId: "h-web1" }, sourceName: "", sourceKind: null, resource: { id: "middleware-core", name: "middleware-core", kind: "container", detail: "running", environment: "", url: null } },
  { source: { type: "host", hostId: "h-web1" }, sourceName: "", sourceKind: null, resource: { id: "nginx.service", name: "nginx.service", kind: "unit", detail: "active", environment: "", url: null } },
];
const USAGE: Record<string, HostSummary> = { "h-web1": { cpu: 38.4, memory: 61.2, disk: 47 }, "h-db1": { cpu: 12.1, memory: 78.9, disk: 93.4 } };

/** `rest` answers what is not logs, errors or traces. */
export const exploreCommands = (context: ObserveContext, rest: Commands): Commands => {
  const refuse = (source: SourceRef) => {
    if (idOf(source) === FAILING) context.fail("authFailed", "gcloud: the login expired, run `gcloud auth login`");
  };
  const reach = async (source: SourceRef) => {
    refuse(source);
    if (source.type === "host") await context.connect(source.hostId);
  };
  return {
    observe_query: async (a: { request: QueryRequest }) => {
      const result = answer(a.request);
      if (!result) return rest.observe_query?.(a) ?? context.fail("unsupported", "mock: metrics");
      await wait(200 + noise(a.request.query.signal.length) * 300);
      await reach(a.request.source);
      return result;
    },
    observe_error: async (a: { source: SourceRef; id: string }) => {
      await wait(250);
      await reach(a.source);
      return detail(a.id) ?? context.fail("notFound", "the occurrence is no longer kept");
    },
    observe_trace: async (a: { source: SourceRef; traceId: string }) => {
      await wait(300);
      await reach(a.source);
      return trace(a.traceId);
    },
    observe_overview: async (a: { source: SourceRef; range: TimeRange; maxPoints: number }) => {
      await wait(300);
      await reach(a.source);
      return overview(a.range, a.maxPoints);
    },
    observe_search: async (a: { text: string }): Promise<SearchResult> => {
      await wait(350);
      const { observeSource, host } = context.entities();
      const words = a.text.toLowerCase().split(/\s+/);
      const nameOf = (s: SourceRef) => (s.type === "host" ? host.find((h) => h.id === s.hostId && context.connected(h.id)) : observeSource.find((x) => x.id === idOf(s)))?.name;
      const failing = observeSource.find((s) => s.id === FAILING);
      return {
        found: FOUND.flatMap((f) => {
          const sourceName = nameOf(f.source);
          return sourceName && words.every((w) => f.resource.name.includes(w)) ? [{ ...f, sourceName }] : [];
        }),
        failures: failing ? [{ sourceName: failing.name, error: { code: "authFailed", message: "gcloud: the login expired", detail: null } }] : [],
      };
    },
    observe_host_summary: (a: { hostId: string }) => (context.connected(a.hostId) ? (USAGE[a.hostId] ?? context.fail("unsupported", "not Linux")) : null),
  };
};
