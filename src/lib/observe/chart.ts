/** What goes into a chart: which series, in which colour, aligned in time. Pure functions. */
import type { Series } from "@/ipc/bindings/Series";
import type { Unit } from "@/ipc/bindings/Unit";

/**
 * Tokens in a fixed order, chosen so that neighbours stay apart for colour-blind readers in every theme. After them the same
 * colours come back with a dashed line; there is no other colour to invent.
 */
export const SERIES_TOKENS = ["tag-blue", "tag-pink", "tag-green", "tag-indigo", "tag-olive", "tag-cyan"] as const;
/** More lines than this cannot be told apart. */
export const MAX_DRAWN = SERIES_TOKENS.length * 2;
export const slotToken = (slot: number) => SERIES_TOKENS[slot % SERIES_TOKENS.length];
export const slotDashed = (slot: number) => slot >= SERIES_TOKENS.length;

export const seriesKey = (s: Series) => `${s.name}\u0000${JSON.stringify(Object.entries(s.labels).sort(([a], [b]) => (a < b ? -1 : 1)))}`;

/** Colour follows the series: one that stays keeps its slot when others come and go. */
export function assignSlots(before: ReadonlyMap<string, number>, keys: readonly string[]): Map<string, number> {
  const slots = new Map<string, number>();
  for (const k of keys) if (before.has(k)) slots.set(k, before.get(k)!);
  const used = new Set(slots.values());
  let next = 0;
  for (const k of keys) {
    if (slots.has(k)) continue;
    while (used.has(next)) next++;
    used.add(next);
    slots.set(k, next);
  }
  return slots;
}

export interface Summary {
  last: number | null;
  min: number | null;
  max: number | null;
  avg: number | null;
}
export function summarize(s: Series): Summary {
  let last: number | null = null;
  let min = Infinity;
  let max = -Infinity;
  let sum = 0;
  let n = 0;
  for (const [, v] of s.points) {
    if (v === null || !Number.isFinite(v)) continue;
    last = v;
    min = Math.min(min, v);
    max = Math.max(max, v);
    sum += v;
    n++;
  }
  return n ? { last, min, max, avg: sum / n } : { last, min: null, max: null, avg: null };
}

/** The ones with the highest peaks, in the order they came. */
export function pickSeries(series: readonly Series[], max = MAX_DRAWN): { shown: Series[]; hidden: number } {
  if (series.length <= max) return { shown: [...series], hidden: 0 };
  const peaks = new Map(series.map((s) => [s, summarize(s).max ?? -Infinity]));
  const kept = new Set([...series].sort((a, b) => peaks.get(b)! - peaks.get(a)!).slice(0, max));
  return { shown: series.filter((s) => kept.has(s)), hidden: series.length - max };
}

/** Series with the same name are told apart by the labels that differ. */
export function displayNames(series: readonly Series[]): string[] {
  const count = new Map<string, number>();
  for (const s of series) count.set(s.name, (count.get(s.name) ?? 0) + 1);
  return series.map((s) => {
    const labels = Object.entries(s.labels);
    if (s.name && count.get(s.name) === 1) return s.name;
    const same = series.filter((x) => x.name === s.name);
    const differing = labels.filter(([k, v]) => same.some((x) => x.labels[k] !== v)).map(([k, v], _, all) => (all.length === 1 ? v : `${k}=${v}`));
    return [s.name, differing.join(", ")].filter(Boolean).join(" ") || "–";
  });
}

type Column = (number | null | undefined)[];
/**
 * Columns of uPlot: moments in seconds, then one per series. `null` breaks the line, `undefined` is only a moment that belongs
 * to another series. A silence longer than two and a half intervals is a break too.
 */
export function alignSeries(series: readonly Series[]): [number[], ...Column[]] {
  const maps = series.map((s) => {
    const points = s.points.filter(([at]) => Number.isFinite(at)).sort((a, b) => a[0] - b[0]);
    const steps = points.slice(1).map((p, i) => p[0] - points[i][0]).filter((d) => d > 0).sort((a, b) => a - b);
    const step = steps[Math.floor(steps.length / 2)] ?? 0;
    const map = new Map<number, number | null>();
    points.forEach(([at, v], i) => {
      const before = points[i - 1]?.[0];
      if (step && before !== undefined && at - before > step * 2.5) map.set(before + step, null);
      map.set(at, v !== null && Number.isFinite(v) ? v : null);
    });
    return map;
  });
  const moments = [...new Set(maps.flatMap((m) => [...m.keys()]))].sort((a, b) => a - b);
  return [moments.map((at) => at / 1000), ...maps.map((m) => moments.map((at) => m.get(at)))];
}

/** From zero, except for a value without a unit that varies little and far from it, such as a temperature. */
export function valueRange(min: number | null, max: number | null, unit: Unit): [number, number] {
  if (min === null || max === null || !Number.isFinite(min) || !Number.isFinite(max)) return [0, unit === "percent" ? 100 : 1];
  const spread = max - min;
  const pad = spread * 0.08 || Math.abs(max) * 0.1 || 1;
  if (min < 0) return [min - pad, max > 0 ? max + pad : 0];
  if (unit === "none" && min > 0 && spread < max * 0.2) return [min - pad, max + pad];
  if (unit === "percent" && max <= 100) return [0, max > 80 ? 100 : Math.max(max * 1.15, 1)];
  return [0, max + (max * 0.08 || 1)];
}

/** Steps of the value axis that read as round numbers in the unit. */
export function axisSteps(unit: Unit): number[] {
  const decimal: number[] = [];
  for (let e = -6; e <= 15; e++) for (const m of [1, 2, 2.5, 5]) if (!(m === 2.5 && e < 0)) decimal.push(Number(`${m}e${e}`));
  if (unit !== "bytes" && unit !== "bytesPerSecond") return decimal;
  const binary: number[] = [];
  for (let e = 0; e <= 50; e++) binary.push(2 ** e);
  return binary;
}

/** Index of the point with a value closest to `at` among the moments of the chart. */
export function nearestValue(column: Column, index: number): number | null {
  for (let d = 0; d <= 2; d++) for (const i of [index - d, index + d]) if (typeof column[i] === "number") return column[i];
  return null;
}
