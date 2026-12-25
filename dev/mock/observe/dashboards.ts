/** Sources, two dashboards and the answers for metrics, alerts and catalogs. The rest is in `explore.ts`. */
import type { Alert } from "@/ipc/bindings/Alert";
import type { AllCapabilities } from "@/ipc/bindings/AllCapabilities";
import type { Capabilities } from "@/ipc/bindings/Capabilities";
import type { CatalogItem } from "@/ipc/bindings/CatalogItem";
import type { CatalogRequest } from "@/ipc/bindings/CatalogRequest";
import type { ObserveQuery } from "@/ipc/bindings/ObserveQuery";
import type { ObserveSource } from "@/ipc/bindings/ObserveSource";
import type { QueryRequest } from "@/ipc/bindings/QueryRequest";
import type { QueryResult } from "@/ipc/bindings/QueryResult";
import type { Series } from "@/ipc/bindings/Series";
import type { Signal } from "@/ipc/bindings/Signal";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { TimeRange } from "@/ipc/bindings/TimeRange";
import type { Unit } from "@/ipc/bindings/Unit";
import type { Widget } from "@/ipc/bindings/Widget";
import type { WidgetKind } from "@/ipc/bindings/WidgetKind";
import type { EditableKind, EntityMap } from "@/ipc/commands";
import type { Commands, ObserveContext } from "./index";

type Lists = { [K in EditableKind]: EntityMap[K][] };
/** The login of its CLI has expired. */
const FAILING = "src-gcp";
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
const noise = (n: number) => {
  const x = Math.sin(n * 12.9898) * 43_758.5453;
  return x - Math.floor(x);
};
const idOf = (s: SourceRef) => (s.type === "source" ? s.sourceId : s.type === "host" ? s.hostId : s.connectionId);

const source = (id: string, name: string, kind: ObserveSource["kind"], patch: Omit<Partial<ObserveSource>, "options"> & { options?: Partial<ObserveSource["options"]> } = {}): ObserveSource => ({
  id, name, kind, url: "", hostId: null, username: "", secretId: null, caCertPath: null, allowPlainHttp: false, environment: "none", ...patch,
  options: { region: "", accountId: "", projectId: "", subscriptionId: "", workspaceId: "", profile: "", orgId: "", jsonPath: "", ...patch.options },
});
const SOURCES: ObserveSource[] = [
  source("src-newrelic", "New Relic shop", "newRelic", { secretId: "s-nr", environment: "production", options: { region: "us", accountId: "1234567" } }),
  source("src-signoz", "SigNoz", "signoz", { url: "https://signoz.example.com", secretId: "s-sz", environment: "staging" }),
  source("src-grafana", "Grafana", "grafana", { url: "https://grafana.example.com", secretId: "s-gf" }),
  source("src-prom", "Prometheus", "prometheus", { url: "http://localhost:9090", hostId: "h-mon" }),
  source(FAILING, "Google Cloud shop", "gcp", { environment: "production", options: { projectId: "shop-prod-311" } }),
  source("src-check", "Shop home page", "httpCheck", { url: "https://www.example.com/health", environment: "production" }),
];
const saved = (sourceId: string): SourceRef => ({ type: "source", sourceId });
const query = (signal: Signal, patch: Omit<Partial<ObserveQuery>, "filters"> & { service?: string }): ObserveQuery => {
  const { service = "", ...rest } = patch;
  return { signal, expression: "", preset: "", dataSource: "", ...rest, filters: { service, environment: "", text: "", onlyErrors: false, traceId: "" } };
};
const widget = (id: string, dashboardId: string, title: string, kind: WidgetKind, from: SourceRef, q: ObserveQuery, [x, y, w, h]: [number, number, number, number], hostId: string | null = null): Widget => ({
  id, dashboardId, title, kind, source: from, sourceHint: "", query: q, hostId, needsReview: false, place: { x, y, w, h },
});
const DB: SourceRef = { type: "database", connectionId: "d-shop" };
const HOST: SourceRef = { type: "host", hostId: "h-db1" };
const WIDGETS: Widget[] = [
  widget("w-up", "dash-shop", "Home page", "number", saved("src-check"), query("metrics", { preset: "status" }), [0, 0, 3, 2]),
  widget("w-cert", "dash-shop", "Certificate expires in", "number", saved("src-check"), query("metrics", { preset: "certificateDays" }), [3, 0, 3, 2]),
  widget("w-orders", "dash-shop", "Orders today", "number", DB, query("metrics", { expression: "SELECT count(*) FROM orders WHERE created_at >= current_date" }), [6, 0, 3, 2]),
  widget("w-p95", "dash-shop", "p95 of $service", "number", saved("src-newrelic"), query("metrics", { expression: "SELECT percentile(duration, 95) FROM Transaction WHERE appName = '$service'" }), [9, 0, 3, 2]),
  widget("w-latency", "dash-shop", "Response time", "series", saved("src-newrelic"), query("metrics", { expression: "SELECT percentile(duration, 50, 95, 99) FROM Transaction WHERE appName = '$service' TIMESERIES" }), [0, 2, 6, 4], "h-web1"),
  widget("w-cpu", "dash-shop", "CPU by server", "series", saved("src-prom"), query("metrics", { expression: '100 - avg by (instance) (rate(node_cpu_seconds_total{mode="idle"}[5m])) * 100' }), [6, 2, 6, 4]),
  widget("w-traffic", "dash-shop", "Orders per minute", "series", DB, query("metrics", { expression: "SELECT date_trunc('minute', created_at) AS time, status, count(*) FROM orders GROUP BY 1, 2" }), [0, 6, 6, 4]),
  widget("w-run", "dash-shop", "Cloud Run instances", "series", saved(FAILING), query("metrics", { expression: "run_googleapis_com:container_instance_count" }), [6, 6, 6, 4]),
  widget("w-errors", "dash-shop", "Errors", "errors", saved("src-newrelic"), query("errors", { service: "$service" }), [0, 10, 7, 4]),
  widget("w-alerts", "dash-shop", "Alerts", "alerts", saved("src-prom"), query("alerts", {}), [7, 10, 5, 4]),
  widget("w-logs", "dash-shop", "Logs", "logs", saved("src-signoz"), query("logs", { service: "$service" }), [0, 14, 12, 5]),
  widget("w-h-cpu", "dash-db", "CPU", "number", HOST, query("metrics", { preset: "cpu" }), [0, 0, 3, 2]),
  widget("w-h-mem", "dash-db", "Memory", "number", HOST, query("metrics", { preset: "memory" }), [3, 0, 3, 2]),
  widget("w-h-size", "dash-db", "Size of the database", "number", DB, query("metrics", { preset: "databaseSize" }), [6, 0, 3, 2]),
  widget("w-h-hit", "dash-db", "Cache hit ratio", "number", DB, query("metrics", { preset: "cacheHitRatio" }), [9, 0, 3, 2]),
  widget("w-h-net", "dash-db", "Network", "series", HOST, query("metrics", { preset: "network" }), [0, 2, 6, 4]),
  widget("w-h-disk", "dash-db", "Disk", "series", HOST, query("metrics", { preset: "disk" }), [6, 2, 6, 4]),
  widget("w-h-slow", "dash-db", "Slow queries", "table", DB, query("metrics", { preset: "slowQueries" }), [0, 6, 12, 4]),
];

/** Saved records of the module. */
export const observeEntities = (empty: boolean): Pick<Lists, "observeSource" | "dashboard" | "widget" | "serviceLink"> =>
  empty
    ? { observeSource: [], dashboard: [], widget: [], serviceLink: [] }
    : {
        observeSource: SOURCES,
        dashboard: [
          { id: "dash-shop", name: "Shop production", favorite: true, rangeMinutes: 60, refreshSecs: 30, variables: [{ name: "service", value: "middleware-core", choices: ["middleware-core", "checkout-web"] }] },
          { id: "dash-db", name: "db-primary", favorite: false, rangeMinutes: 180, refreshSecs: 60, variables: [] },
        ],
        widget: WIDGETS,
        serviceLink: [],
      };

const caps = (signals: Signal[], languages: Capabilities["languages"], trace = false, services = false): Capabilities => ({ signals, languages, trace, services });
const CAPABILITIES: AllCapabilities = {
  sources: {
    prometheus: caps(["metrics", "alerts"], { metrics: "PromQL" }),
    grafana: caps(["metrics", "logs", "alerts", "traces"], { metrics: "Grafana", logs: "Grafana", traces: "Grafana" }, true),
    loki: caps(["metrics", "logs"], { metrics: "LogQL", logs: "LogQL" }),
    alertmanager: caps(["alerts"], {}),
    signoz: caps(["metrics", "logs", "errors", "traces", "alerts"], { metrics: "PromQL", logs: "SigNoz", traces: "SigNoz" }, true, true),
    newRelic: caps(["metrics", "logs", "errors", "traces", "alerts"], { metrics: "NRQL", logs: "NRQL", errors: "NRQL", traces: "NRQL" }, true, true),
    gcp: caps(["metrics", "logs", "errors", "traces"], { metrics: "PromQL", logs: "Cloud Logging", traces: "Cloud Trace" }, true),
    azure: caps(["metrics", "logs", "errors", "traces"], { metrics: "KQL", logs: "KQL", errors: "KQL", traces: "KQL" }, true, true),
    aws: caps(["metrics", "logs", "errors", "traces", "alerts"], { metrics: "CloudWatch", logs: "Logs Insights", errors: "Logs Insights", traces: "X-Ray" }, true),
    httpCheck: caps(["metrics"], {}),
    httpJson: caps(["metrics"], {}),
  },
  host: caps(["metrics", "logs", "errors"], {}),
  database: caps(["metrics"], { metrics: "SQL" }),
};

const item = (id: string, name = "", detail = "", signal: Signal | null = null): CatalogItem => ({ id, name, detail, signal });
const HOST_PRESETS = ["cpu", "memory", "disk", "load", "network", "uptime", "processes", "containers", "containerCpu", "containerMemory", "failedUnits"];
const DB_PRESETS = ["connections", "activeQueries", "slowQueries", "locks", "databaseSize", "largestTables", "cacheHitRatio"];
const METRICS: CatalogItem[] = [
  item("node_memory_MemAvailable_bytes", "node_memory_MemAvailable_bytes", "Memory information field MemAvailable_bytes"),
  item("node_load1", "node_load1", "1m load average"),
  item("node_filesystem_avail_bytes", "node_filesystem_avail_bytes", "Filesystem space available to non-root users in bytes"),
  item("http_requests_total", "http_requests_total", "Total number of HTTP requests made"),
  item("http_request_duration_seconds_sum", "http_request_duration_seconds_sum", "Duration of the HTTP requests"),
  item("process_resident_memory_bytes", "process_resident_memory_bytes", "Resident memory size in bytes"),
];
function catalog(kind: ObserveSource["kind"] | "host" | "database", { kind: wanted, text }: CatalogRequest): CatalogItem[] {
  const has = (i: CatalogItem) => `${i.id} ${i.name} ${i.detail}`.toLowerCase().includes(text.toLowerCase());
  switch (wanted) {
    case "presets":
      return (kind === "host" ? HOST_PRESETS : kind === "database" ? DB_PRESETS : kind === "httpCheck" ? ["status", "responseTime", "certificateDays"] : CAPABILITIES.sources[kind]?.services && kind !== "azure" ? ["latency", "throughput", "errorRate"] : []).map((id) => item(id, "", "", "metrics"));
    case "metrics":
      return kind === "host" || kind === "database" || !CAPABILITIES.sources[kind]?.languages.metrics ? [] : METRICS.filter(has);
    case "dataSources":
      return kind === "grafana" ? [item("prom-uid", "Prometheus prod", "prometheus"), item("loki-uid", "Loki", "loki")] : [];
    case "services":
      return kind === "host" ? [item("container:shop-api"), item("unit:nginx")] : ["middleware-core", "checkout-web"].map((id) => item(id));
    case "environments":
      return ["production", "staging"].map((id) => item(id));
    case "accounts":
      return kind === "aws" ? ["default", "shop-readonly"].map((id) => item(id)) : kind === "newRelic" ? [item("1234567", "Shop"), item("7654321", "Shop staging")] : [item("shop-prod-311", "Shop production"), item("shop-staging-204", "Shop staging")];
    case "workspaces":
      return [item("0d6f2a51-1111-4222-8333-944455566677", "shop-logs", "brazilsouth")];
    case "regions":
      return ["sa-east-1", "us-east-1", "eu-west-1"].map((id) => item(id));
  }
}

const STEP = 60_000;
/** Whole minutes, so that the line does not dance at every refresh. */
function series(name: string, unit: Unit, { fromMs, toMs }: TimeRange, maxPoints: number, value: (n: number) => number | null, labels: Record<string, string> = {}): Series {
  const step = Math.max(STEP, Math.ceil((toMs - fromMs) / Math.min(maxPoints, 180) / STEP) * STEP);
  const points: Series["points"] = [];
  for (let at = Math.ceil(fromMs / step) * step; at <= toMs; at += step) points.push([at, value(at / step)]);
  return { name, labels, unit, points };
}
const wave = (seed: number, base: number, swing: number, jitter: number) => (n: number) => Math.max(0, base + Math.sin(n / 9 + seed) * swing + (noise(n + seed * 100) - 0.5) * jitter);
const cell = (column: string, value: string): QueryResult => ({ type: "table", columns: [column], rows: [[value]], truncated: false });
const MB = 1024 * 1024;

function hostMetric(preset: string, range: TimeRange, points: number): QueryResult | null {
  const one = (name: string, unit: Unit, value: (n: number) => number | null, labels = {}) => series(name, unit, range, points, value, labels);
  switch (preset) {
    case "cpu":
      return { type: "series", series: [one("cpu", "percent", wave(1, 34, 12, 14))] };
    case "memory":
      return { type: "series", series: [one("memory", "percent", wave(2, 78, 2, 1))] };
    case "disk":
      return { type: "series", series: ["/", "/var", "/var/lib/postgresql"].map((mount, i) => one(mount, "percent", (n) => [41, 63, 88][i] + (n % 60) / 60, { mount })) };
    case "load":
      return { type: "series", series: ["1 min", "5 min", "15 min"].map((name, i) => one(name, "none", wave(i, 1.4, 0.5 / (i + 1), 0.7 / (i + 1)))) };
    case "network":
      // Two holes: the host was disconnected.
      return { type: "series", series: ["received", "sent"].map((name, i) => one(name, "bytesPerSecond", (n) => (n % 53 < 5 ? null : wave(i + 3, [4.2, 11][i] * MB, 2 * MB, 2 * MB)(n)), { interface: "eth0" })) };
    case "containerCpu":
    case "containerMemory":
      return { type: "series", series: Array.from({ length: 17 }, (_, i) => one(`worker-${i + 1}`, preset === "containerCpu" ? "percent" : "bytes", wave(i, preset === "containerCpu" ? 4 + i * 3 : (90 + i * 25) * MB, preset === "containerCpu" ? 3 : 8 * MB, preset === "containerCpu" ? 4 : 6 * MB))) };
    case "uptime":
      return { type: "series", series: [one("uptime", "seconds", () => 41 * 86_400)] };
    case "processes":
      return { type: "table", columns: ["pid", "user", "cpu", "memory", "command"], rows: [["812", "postgres", "31.2", "12.4", "postgres: writer"], ["1931", "postgres", "8.4", "6.1", "postgres: app shop 10.20.0.11"], ["420", "root", "1.1", "0.4", "sshd"]], truncated: false };
    case "containers":
      return { type: "table", columns: ["name", "state", "restarts", "image"], rows: [["shop-api", "running", "0", "shop/api:2026.11.3"], ["shop-worker", "restarting", "14", "shop/worker:2026.11.3"]], truncated: false };
    case "failedUnits":
      return { type: "table", columns: ["unit", "since", "description"], rows: [["certbot.service", "2026-11-18 03:12:09", "Renew the certificates"]], truncated: false };
    default:
      return null;
  }
}
function databaseMetric({ preset, expression }: ObserveQuery, range: TimeRange): QueryResult | null {
  if (/date_trunc/i.test(expression)) {
    const last = Math.floor(range.toMs / STEP);
    const rows = Array.from({ length: 120 }, (_, i) => last - 119 + i).flatMap((h) => ["paid", "failed"].map((status, k) => [new Date(h * STEP).toISOString().slice(0, 19).replace("T", " "), status, String(Math.round(k ? noise(h) * 3 : 18 + noise(h + 3) * 14))]));
    return { type: "table", columns: ["time", "status", "count"], rows, truncated: false };
  }
  if (expression) return /count\(/i.test(expression) ? cell("count", "3182") : { type: "table", columns: ["id", "status", "total"], rows: [["9007199254740993", "paid", "249.90"], ["9007199254740994", "failed", null]], truncated: false };
  switch (preset) {
    case "databaseSize":
      return cell("bytes", "53687091200");
    case "cacheHitRatio":
      return cell("ratio", "99.37");
    case "connections":
      return { type: "table", columns: ["connections", "maximum"], rows: [["64", "200"]], truncated: false };
    case "locks":
    case "activeQueries":
      return { type: "table", columns: ["pid", "seconds", "query"], rows: [], truncated: false };
    default:
      return { type: "table", columns: ["query", "calls", "mean_ms", "total_ms"], rows: [["SELECT * FROM orders WHERE customer_id = $1 ORDER BY created_at DESC", "48213", "38.4", "1851379"], ["UPDATE stock SET quantity = quantity - $1 WHERE sku = $2", "9120", "21.7", "197904"], ["SELECT count(*) FROM order_items oi JOIN products p ON p.id = oi.product_id", "310", "812.9", "251999"]], truncated: false };
  }
}
const ALERTS = (): Alert[] => [
  { name: "HighDiskUsage", severity: "critical", sinceMs: Date.now() - 47 * STEP, summary: "/var/lib/postgresql is 88% full on db-primary", silenced: false, labels: { instance: "db-primary", mountpoint: "/var/lib/postgresql" }, url: "https://grafana.example.com/alerting/list" },
  { name: "PodRestarting", severity: "warning", sinceMs: Date.now() - 190 * STEP, summary: "shop-worker restarted 14 times", silenced: false, labels: { container: "shop-worker" }, url: null },
  { name: "BackupLate", severity: "info", sinceMs: Date.now() - 900 * STEP, summary: "The last backup is 15 h old", silenced: true, labels: { job: "backup" }, url: null },
];
function metrics(kind: ObserveSource["kind"], q: ObserveQuery, range: TimeRange, points: number): QueryResult {
  if (kind === "httpCheck") {
    if (q.preset === "status") return { type: "series", series: [series("status", "none", range, points, () => 1)] };
    if (q.preset === "certificateDays") return { type: "series", series: [series("certificate", "days", range, points, () => 23)] };
    return { type: "series", series: [series("response", "milliseconds", range, points, wave(5, 210, 40, 90))] };
  }
  if (kind === "httpJson") return { type: "series", series: [series("value", "count", range, points, wave(6, 420, 30, 20))] };
  if (q.preset === "latency") return { type: "series", series: ["p50", "p95", "p99"].map((name, i) => series(name, "milliseconds", range, points, wave(i, [42, 184, 610][i], [4, 30, 120][i], [9, 40, 210][i]))) };
  if (q.preset === "throughput") return { type: "series", series: [series("throughput", "perMinute", range, points, wave(3, 380, 90, 60))] };
  if (q.preset === "errorRate") return { type: "series", series: [series("errorRate", "percent", range, points, wave(4, 1.2, 0.5, 0.9))] };
  if (/percentile\(duration, 95\)/.test(q.expression)) return { type: "series", series: [series("p95", "milliseconds", range, points, wave(2, 184, 30, 40))] };
  if (/percentile/.test(q.expression)) return { type: "series", series: ["p50", "p95", "p99"].map((name, i) => series(name, "milliseconds", range, points, wave(i, [42, 184, 610][i], [4, 30, 120][i], [9, 40, 210][i]))) };
  if (/cpu/i.test(q.expression)) return { type: "series", series: ["web-01", "web-02", "db-primary", "monitoring"].map((instance, i) => series("", "percent", range, points, wave(i * 2, [62, 48, 31, 12][i], [14, 11, 6, 2][i], [10, 9, 8, 3][i]), { instance })) };
  const unit: Unit = /bytes/.test(q.expression) ? "bytes" : /duration/.test(q.expression) ? "seconds" : "none";
  const size = unit === "bytes" ? 3.1e9 : unit === "seconds" ? 0.24 : 1.8;
  return { type: "series", series: ["web-01", "web-02"].map((instance, i) => series(q.expression || "value", unit, range, points, wave(i, size, size / 6, size / 8), { instance })) };
}

export const dashboardCommands = (context: ObserveContext): Commands => {
  const kindOf = (ref: SourceRef) => (ref.type === "source" ? (context.entities().observeSource.find((s) => s.id === ref.sourceId)?.kind ?? context.fail("notFound", "the source was deleted")) : ref.type);
  const hostOf = (ref: SourceRef): string | null => {
    const { observeSource, dbConnection } = context.entities();
    if (ref.type === "host") return ref.hostId;
    return (ref.type === "source" ? observeSource.find((s) => s.id === ref.sourceId) : dbConnection.find((d) => d.id === ref.connectionId))?.hostId ?? null;
  };
  const reach = async (ref: SourceRef, open: boolean) => {
    if (idOf(ref) === FAILING) context.fail("authFailed", "gcloud: the login expired, run `gcloud auth login`");
    const host = hostOf(ref);
    if (!host || context.connected(host)) return;
    if (!open) context.fail("network", "the host is not connected");
    await context.connect(host);
  };
  const checkDraft = (s: ObserveSource, secret: string | null) => {
    if (s.url.startsWith("http://") && (secret ?? s.secretId) && !s.hostId && !s.allowPlainHttp && !/\/\/(localhost|127\.)/.test(s.url)) context.fail("confirmationRequired", "the token would travel unencrypted: use https or an SSH host");
    if (s.id === FAILING || secret === "wrong") context.fail("authFailed", "401 Unauthorized");
  };
  return {
    observe_capabilities: () => CAPABILITIES,
    observe_test: async ({ source: s, secret }: { source: ObserveSource; secret: string | null }) => {
      await wait(500);
      checkDraft(s, secret);
      if (s.hostId) await context.connect(s.hostId);
      return { description: { prometheus: "Prometheus 3.5.0", grafana: "Grafana 12.3.0", newRelic: "Account 1234567" }[s.kind as string] ?? "" };
    },
    observe_catalog: async ({ source: ref, request }: { source: SourceRef; request: CatalogRequest }) => {
      await wait(150);
      if (ref.type !== "database") await reach(ref, true);
      return catalog(kindOf(ref), request);
    },
    observe_catalog_draft: async ({ source: s, secret, request }: { source: ObserveSource; secret: string | null; request: CatalogRequest }) => {
      await wait(400);
      checkDraft(s, secret);
      return catalog(s.kind, request);
    },
    /** Metrics and alerts; `explore.ts` answers the other signals before this. */
    observe_query: async ({ request: { source: ref, query: q, range, maxPoints }, connect }: { request: QueryRequest; connect: boolean }): Promise<QueryResult> => {
      await wait(180 + noise(idOf(ref).length + q.preset.length + q.expression.length) * 500);
      await reach(ref, connect);
      if (q.signal === "alerts") return { type: "alerts", alerts: ALERTS() };
      const kind = kindOf(ref);
      const result = kind === "host" ? hostMetric(q.preset, range, maxPoints) : kind === "database" ? databaseMetric(q, range) : metrics(kind, q, range, maxPoints);
      return result ?? context.fail("unsupported", `mock: ${q.preset}`);
    },
    dashboard_export: () => null,
    /** One widget without a source, and one that also has a query to review. */
    dashboard_import: () => {
      const lists = context.entities();
      const id = `dash-${Math.random().toString(36).slice(2, 8)}`;
      const dashboard = { id, name: "Imported: queues", favorite: false, rangeMinutes: 60, refreshSecs: 0, variables: [] };
      const [cpu, sql] = [WIDGETS[5], WIDGETS[6]];
      lists.dashboard = [...lists.dashboard, dashboard];
      lists.widget = [
        ...lists.widget,
        { ...cpu, id: `${id}-1`, dashboardId: id, title: "CPU of the workers", source: null, sourceHint: "SSH", query: query("metrics", { preset: "cpu" }), place: { x: 0, y: 0, w: 6, h: 4 } },
        { ...sql, id: `${id}-2`, dashboardId: id, title: "Pending jobs", source: null, sourceHint: "shop (replica)", needsReview: true, query: query("metrics", { expression: "SELECT queue, count(*) AS pending\nFROM jobs\nGROUP BY queue" }), kind: "table", place: { x: 6, y: 0, w: 6, h: 4 } },
      ];
      return dashboard;
    },
  };
};
