import { i18n } from "@/i18n";

const locale = () => i18n.global.locale.value;

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB", "PB"];
  let v = n;
  let i = -1;
  do {
    v /= 1024;
    i++;
  } while (v >= 1023.95 && i < units.length - 1);
  return `${v.toLocaleString(locale(), { maximumFractionDigits: 1 })} ${units[i]}`;
}

export const formatNumber = (n: number) => n.toLocaleString(locale());

export function formatDate(ms: number | null): string {
  if (ms === null) return "";
  return new Date(ms).toLocaleString(locale(), {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

/** Day without a time, as `YYYY-MM-DD`; the time zone does not move it. */
export const formatDay = (day: string) => new Date(day).toLocaleDateString(locale(), { timeZone: "UTC", year: "numeric", month: "2-digit", day: "2-digit" });

export function formatDuration(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)} ms`;
  const s = ms / 1000;
  if (s < 60) return `${s.toLocaleString(locale(), { maximumFractionDigits: s < 10 ? 2 : 1 })} s`;
  const total = Math.round(s);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  return h ? `${h} h ${m} min` : `${m} min ${total % 60} s`;
}
