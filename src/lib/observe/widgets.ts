/** What a widget accepts, how an answer fits in it, and where it sits in the grid. Pure functions. */
import type { QueryResult } from "@/ipc/bindings/QueryResult";
import type { Series } from "@/ipc/bindings/Series";
import type { Signal } from "@/ipc/bindings/Signal";
import type { Unit } from "@/ipc/bindings/Unit";
import type { Widget } from "@/ipc/bindings/Widget";
import type { WidgetKind } from "@/ipc/bindings/WidgetKind";
import type { WidgetPlace } from "@/ipc/bindings/WidgetPlace";
import { summarize } from "./chart";
import { newQuery } from "./parse";

export const WIDGET_KINDS = ["series", "number", "table", "logs", "errors", "traces", "alerts"] as const satisfies readonly WidgetKind[];
export const SIGNAL_OF: Record<WidgetKind, Signal> = { series: "metrics", number: "metrics", table: "metrics", logs: "logs", errors: "errors", traces: "traces", alerts: "alerts" };
export const kindsFor = (signals: readonly Signal[]): WidgetKind[] => WIDGET_KINDS.filter((k) => signals.includes(SIGNAL_OF[k]));

export const newWidget = (dashboardId = ""): Widget => ({
  id: "",
  dashboardId,
  title: "",
  kind: "series",
  source: null,
  sourceHint: "",
  query: newQuery(),
  hostId: null,
  needsReview: false,
  place: { x: 0, y: 0, ...DEFAULT_SIZE.series },
});

// Results

const NUMBER = /^[-+]?(\d+(\.\d*)?|\.\d+)([eE][-+]?\d+)?$/;
const MOMENT = /^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::(\d{2})(\.\d+)?)?\s*(Z|UTC|[-+]\d{2}(?::?\d{2})?)?)?$/i;
const TIME_NAME = /^(time|ts|timestamp|date|datetime|at|bucket)$|_(at|time|ts)$/i;

/** Milliseconds. Without a time zone it is UTC, which is what most servers write. */
export function parseMoment(text: string): number | null {
  const m = MOMENT.exec(text.trim());
  if (!m) return null;
  const [, y, mo, d, h = "00", mi = "00", s = "00", fraction = "", zone = "Z"] = m;
  const digits = zone.replace(":", "");
  const offset = /^[-+]/.test(zone) ? `${digits.slice(0, 3)}:${digits.slice(3) || "00"}` : "Z";
  const at = Date.parse(`${y}-${mo}-${d}T${h}:${mi}:${s}${fraction.slice(0, 4)}${offset}`);
  return Number.isNaN(at) ? null : at;
}
/** Seconds or milliseconds since 1970, only in a column whose name says it is a moment. */
const parseEpoch = (text: string) => (/^\d{10}(\.\d+)?$/.test(text) ? Number(text) * 1000 : /^\d{13}$/.test(text) ? Number(text) : null);

type Table = Extract<QueryResult, { type: "table" }>;
/** `null` when there is no column of moments or none of numbers. */
export function tableToSeries({ columns, rows }: Table): Series[] | null {
  const values = (c: number) => rows.flatMap((r) => (r[c] === null || r[c] === undefined ? [] : [r[c]]));
  const all = (c: number, test: (v: string) => boolean) => {
    const list = values(c);
    return list.length > 0 && list.every(test);
  };
  const readers = columns.map((name, c) =>
    all(c, (v) => parseMoment(v) !== null) ? parseMoment : TIME_NAME.test(name) && all(c, (v) => parseEpoch(v) !== null) ? parseEpoch : null,
  );
  const time = readers.findIndex((r) => r !== null);
  if (time < 0) return null;
  const read = readers[time]!;
  const numeric = columns.flatMap((_, c) => (c !== time && !readers[c] && all(c, (v) => NUMBER.test(v)) ? [c] : []));
  if (!numeric.length) return null;
  // The other columns say what the row is about: one series for each combination.
  const names = columns.flatMap((_, c) => (c !== time && !readers[c] && !numeric.includes(c) && values(c).length ? [c] : []));
  const series = new Map<string, Series>();
  for (const row of rows) {
    const at = row[time] === null || row[time] === undefined ? null : read(row[time]);
    if (at === null) continue;
    const group = names.map((c) => row[c] ?? "").join(" · ");
    for (const c of numeric) {
      const key = `${c}\u0000${group}`;
      const name = !group ? columns[c] : numeric.length > 1 ? `${group} · ${columns[c]}` : group;
      const found = series.get(key) ?? { name, labels: {}, unit: "none" as const, points: [] };
      series.set(key, found);
      const v = row[c];
      found.points.push([at, v === null || v === undefined ? null : Number(v)]);
    }
  }
  for (const s of series.values()) s.points.sort((a, b) => a[0] - b[0]);
  return [...series.values()];
}

export interface Figure {
  name: string;
  /** Text when it is not a number, or is an integer that would lose digits. */
  value: number | string | null;
  unit: Unit;
}
/** MySQL and MariaDB only tell the lag among everything else about the replica. */
const LAG = /^seconds_behind_(source|master)$/i;
/** The first cell of a table; the most recent value of each series. */
export function toFigures(result: QueryResult): Figure[] | null {
  if (result.type === "series") return result.series.map((s) => ({ name: s.name, value: summarize(s).last, unit: s.unit }));
  if (result.type !== "table") return null;
  if (!result.columns.length || !result.rows.length) return [];
  const column = Math.max(0, result.columns.findIndex((c) => LAG.test(c)));
  const text = result.rows[0][column] ?? null;
  const exact = text !== null && NUMBER.test(text) && (!/^[-+]?\d+$/.test(text) || Number.isSafeInteger(Number(text)));
  return [{ name: result.columns[column], value: exact ? Number(text) : text, unit: "none" }];
}

// Grid

export const COLUMNS = 12;
export const MIN_SIZE = { w: 2, h: 2 };
export const MAX_HEIGHT = 20;
export const DEFAULT_SIZE: Record<WidgetKind, { w: number; h: number }> = {
  series: { w: 6, h: 4 },
  number: { w: 3, h: 2 },
  table: { w: 6, h: 4 },
  logs: { w: 12, h: 5 },
  errors: { w: 6, h: 4 },
  traces: { w: 6, h: 4 },
  alerts: { w: 6, h: 4 },
};
export interface Placed {
  id: string;
  place: WidgetPlace;
}

export const collides = (a: WidgetPlace, b: WidgetPlace) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
export function clampPlace(p: WidgetPlace): WidgetPlace {
  const whole = (n: number, min: number, max: number) => Math.min(max, Math.max(min, Math.round(n) || 0));
  const w = whole(p.w, MIN_SIZE.w, COLUMNS);
  return { x: whole(p.x, 0, COLUMNS - w), y: whole(p.y, 0, 5000), w, h: whole(p.h, MIN_SIZE.h, MAX_HEIGHT) };
}
const inOrder = (a: Placed, b: Placed) => a.place.y - b.place.y || a.place.x - b.place.x || (a.id < b.id ? -1 : 1);

/**
 * Without overlaps or empty rows, in the order of the grid. Two devices may have put widgets in the same place, so this runs on
 * what is saved too. `first` keeps the place it asks for and pushes the others down.
 */
export function arrange<T extends Placed>(items: readonly T[], first?: string): T[] {
  const placed: T[] = [];
  const free = (place: WidgetPlace) => !placed.some((p) => collides(p.place, place));
  const settle = (item: T, place: WidgetPlace) => {
    // On its way down, the first one leaves room behind it: who was there goes up instead of further down.
    const top = first !== undefined && placed[0]?.id === first ? placed[0].place.y : -1;
    if (place.y < top) for (let y = 0; y < place.y && !free(place); y++) if (free({ ...place, y })) place = { ...place, y };
    while (!free(place)) place = { ...place, y: place.y + 1 };
    placed.push({ ...item, place });
  };
  const sorted = items.map((i) => ({ ...i, place: clampPlace(i.place) })).sort((a, b) => Number(b.id === first) - Number(a.id === first) || inOrder(a, b));
  for (const item of sorted) settle(item, item.place);
  const order = placed.splice(0).sort(inOrder);
  for (const item of order) {
    let place = item.place;
    while (place.y > 0 && free({ ...place, y: place.y - 1 })) place = { ...place, y: place.y - 1 };
    placed.push({ ...item, place });
  }
  return placed.sort(inOrder);
}

export const placeItem = <T extends Placed>(items: readonly T[], id: string, place: WidgetPlace): T[] =>
  arrange(items.map((i) => (i.id === id ? { ...i, place: clampPlace(place) } : i)), id);

/** First hole where it fits, from the top. */
export function freePlace(items: readonly Placed[], size: { w: number; h: number }): WidgetPlace {
  const bottom = Math.max(0, ...items.map((i) => i.place.y + i.place.h));
  for (let y = 0; y < bottom; y++) {
    for (let x = 0; x + size.w <= COLUMNS; x++) {
      const place = { x, y, ...size };
      if (!items.some((i) => collides(i.place, place))) return place;
    }
  }
  return { x: 0, y: bottom, ...size };
}

/** The same widgets in a narrow pane: two halves or one below the other, in reading order. Nothing of this is saved. */
export function narrow<T extends Placed>(items: readonly T[], columns: 1 | 2): T[] {
  const out: T[] = [];
  let y = 0;
  let open: { bottom: number } | null = null;
  for (const item of [...items].sort(inOrder)) {
    const { w, h } = item.place;
    const half = columns === 2 && w <= COLUMNS / 2;
    if (half && open) {
      out.push({ ...item, place: { x: 6, y, w: 6, h } });
      y = Math.max(open.bottom, y + h);
      open = null;
      continue;
    }
    if (open) {
      y = open.bottom;
      open = null;
    }
    out.push({ ...item, place: { x: 0, y, w: half ? 6 : COLUMNS, h } });
    if (half) open = { bottom: y + h };
    else y += h;
  }
  return out;
}

const samePlace = (a: WidgetPlace, b: WidgetPlace) => a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h;
/** Only what moved is saved: each widget is a record of its own. */
export const movedItems = <T extends Placed>(before: readonly Placed[], after: readonly T[]): T[] =>
  after.filter((a) => !samePlace(before.find((b) => b.id === a.id)?.place ?? { x: -1, y: -1, w: 0, h: 0 }, a.place));
