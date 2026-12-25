/** Values of the sources as text, by unit. */
import { i18n, t } from "@/i18n";
import type { Unit } from "@/ipc/bindings/Unit";
import { formatBytes, formatDuration } from "../format";

const locale = () => i18n.global.locale.value;
const digits = (n: number, maximumFractionDigits: number) => n.toLocaleString(locale(), { maximumFractionDigits });

/** Short: 0.034, 12.3, 1,284, 12.9K. */
export function formatPlain(n: number): string {
  const size = Math.abs(n);
  if (size >= 10_000) return n.toLocaleString(locale(), { notation: "compact", maximumFractionDigits: 1 });
  if (size >= 100) return digits(n, size >= 1000 ? 0 : 1);
  if (size >= 1 || n === 0) return digits(n, 2);
  return n.toLocaleString(locale(), { maximumSignificantDigits: 2 });
}

const DAY = 86_400_000;
function formatSpan(ms: number): string {
  if (ms < 1000) return `${formatPlain(ms)} ms`;
  return ms < 2 * DAY ? formatDuration(ms) : t("observe.dashboard.days", { n: digits(ms / DAY, 1) });
}

export function formatValue(value: number | null | undefined, unit: Unit): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "–";
  if (value < 0 && !["none", "count", "percent"].includes(unit)) return `-${formatValue(-value, unit)}`;
  switch (unit) {
    case "percent":
      return `${digits(value, Math.abs(value) < 10 ? 2 : 1)}%`;
    case "bytes":
      return formatBytes(value < 1024 ? Math.round(value) : value);
    case "bytesPerSecond":
      return `${formatBytes(value < 1024 ? Math.round(value) : value)}/s`;
    case "milliseconds":
      return formatSpan(value);
    case "seconds":
      return formatSpan(value * 1000);
    case "perSecond":
      return `${formatPlain(value)}/s`;
    case "perMinute":
      return `${formatPlain(value)}/min`;
    case "days":
      return t("observe.dashboard.days", { n: digits(value, 1) });
    default:
      return formatPlain(value);
  }
}

/** Moment of a point; the day only appears when the period goes past one. */
export const formatMoment = (ms: number, spanMs: number) =>
  new Date(ms).toLocaleString(locale(), {
    ...(spanMs > DAY && { month: "2-digit", day: "2-digit" }),
    hour: "2-digit",
    minute: "2-digit",
    ...(spanMs <= 2 * 3_600_000 && { second: "2-digit" }),
  });
