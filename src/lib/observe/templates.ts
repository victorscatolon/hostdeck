/** Dashboards to start from. What the chosen source does not offer is left out. */
import type { DashboardVariable } from "@/ipc/bindings/DashboardVariable";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { Widget } from "@/ipc/bindings/Widget";
import type { WidgetKind } from "@/ipc/bindings/WidgetKind";
import { newQuery } from "./parse";
import { arrange, newWidget, SIGNAL_OF } from "./widgets";

export const TEMPLATES = ["empty", "host", "service", "database"] as const;
export type Template = (typeof TEMPLATES)[number];
/** `title` is a key of `observe.dashboard.preset` or `observe.dashboard.widgetTitle`. */
export interface Plan {
  widgets: Omit<Widget, "id" | "dashboardId">[];
  variables: DashboardVariable[];
}
type Cell = [preset: string, kind: WidgetKind, x: number, y: number, w: number, h: number];

const HOST: Cell[] = [
  ["cpu", "number", 0, 0, 3, 2],
  ["memory", "number", 3, 0, 3, 2],
  ["disk", "number", 6, 0, 3, 2],
  ["uptime", "number", 9, 0, 3, 2],
  ["cpu", "series", 0, 2, 6, 4],
  ["memory", "series", 6, 2, 6, 4],
  ["network", "series", 0, 6, 6, 4],
  ["load", "series", 6, 6, 6, 4],
  ["processes", "table", 0, 10, 6, 4],
  ["containers", "table", 6, 10, 6, 4],
  ["failedUnits", "table", 0, 14, 6, 3],
];
const DATABASE: Cell[] = [
  ["connections", "number", 0, 0, 2, 2],
  ["activeQueries", "number", 2, 0, 2, 2],
  ["databaseSize", "number", 4, 0, 3, 2],
  ["cacheHitRatio", "number", 7, 0, 2, 2],
  ["replicationLag", "number", 9, 0, 3, 2],
  ["slowQueries", "table", 0, 2, 12, 4],
  ["locks", "table", 0, 6, 6, 4],
  ["largestTables", "table", 6, 6, 6, 4],
];
const CHECK: Cell[] = [
  ["status", "number", 0, 0, 3, 2],
  ["certificateDays", "number", 0, 2, 3, 2],
  ["responseTime", "series", 3, 0, 9, 4],
];
/** Of a source that knows the services. */
const SERVICE: Cell[] = [
  ["latency", "series", 0, 0, 4, 4],
  ["throughput", "series", 4, 0, 4, 4],
  ["errorRate", "series", 8, 0, 4, 4],
];
/** What the core offers when everything is installed, for a source that does not answer when the dashboard is made. */
export const HOST_PRESETS: ReadonlySet<string> = new Set(HOST.map(([preset]) => preset));
export const CHECK_PRESETS: ReadonlySet<string> = new Set(CHECK.map(([preset]) => preset));

type Title = (key: string) => string;
const widget = (source: SourceRef, title: string, kind: WidgetKind, place: Widget["place"], hostId: string | null): Plan["widgets"][number] => {
  const { sourceHint, needsReview } = newWidget();
  return { title, kind, source, sourceHint, needsReview, hostId, place, query: newQuery(SIGNAL_OF[kind]) };
};
/** `presets` is what the catalog of the source has; closes the gaps of what is missing. */
function fromPresets(cells: Cell[], source: SourceRef, presets: ReadonlySet<string>, title: Title, hostId: string | null) {
  const made = cells.flatMap(([preset, kind, x, y, w, h], i) => {
    if (!presets.has(preset)) return [];
    const base = widget(source, title(`preset.${preset}`), kind, { x, y, w, h }, hostId);
    return [{ id: String(i).padStart(3, "0"), place: base.place, widget: { ...base, query: { ...base.query, preset } } }];
  });
  return arrange(made).map((m) => ({ ...m.widget, place: m.place }));
}
export const hostPlan = (source: SourceRef, presets: ReadonlySet<string>, title: Title, hostId: string | null): Plan => ({ widgets: fromPresets(HOST, source, presets, title, hostId), variables: [] });
export const databasePlan = (source: SourceRef, presets: ReadonlySet<string>, title: Title, hostId: string | null): Plan => ({ widgets: fromPresets(DATABASE, source, presets, title, hostId), variables: [] });

export interface ServiceChoice {
  check: SourceRef | null;
  checkPresets: ReadonlySet<string>;
  /** Where the logs and errors come from. */
  telemetry: SourceRef | null;
  telemetryPresets: ReadonlySet<string>;
  signals: readonly string[];
  service: string;
  hostId: string | null;
}
const ofService = (w: Plan["widgets"][number]): typeof w => ({ ...w, query: { ...w.query, filters: { ...w.query.filters, service: "$service" } } });
export function servicePlan(c: ServiceChoice, title: Title): Plan {
  const widgets = c.check ? fromPresets(CHECK, c.check, c.checkPresets, title, c.hostId) : [];
  let y = Math.max(0, ...widgets.map((w) => w.place.y + w.place.h));
  if (c.telemetry) {
    const measured = fromPresets(SERVICE, c.telemetry, c.telemetryPresets, title, c.hostId).map((w) => ofService({ ...w, place: { ...w.place, y: w.place.y + y } }));
    widgets.push(...measured);
    if (measured.length) y += 4;
    const rows = [["errors", 4], ["logs", 5]] as const;
    for (const [kind, h] of rows) {
      if (!c.signals.includes(kind)) continue;
      const base = widget(c.telemetry, title(`widgetTitle.${kind}`), kind, { x: 0, y, w: 12, h }, c.hostId);
      widgets.push(ofService(base));
      y += h;
    }
  }
  return { widgets, variables: [{ name: "service", value: c.service, choices: c.service ? [c.service] : [] }] };
}
