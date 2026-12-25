/** Dates in the format of moment.js, which Obsidian uses in daily notes and templates. */
import { i18n } from "@/i18n";

const TOKEN = /\[([^\]]*)\]|YYYY|YY|MMMM|MMM|MM|M|Do|DDDD|DDD|DD|D|dddd|ddd|dd|d|HH|H|hh|h|mm|m|ss|s|SSS|A|a|WW|W|ww|w|GGGG|gggg|E|Q|X|x|ZZ|Z/g;
const DAY = 86_400_000;
const pad = (n: number, size = 2) => String(n).padStart(size, "0");
const midnight = (d: Date) => Date.UTC(d.getFullYear(), d.getMonth(), d.getDate());
const dayOfYear = (d: Date) => (midnight(d) - Date.UTC(d.getFullYear(), 0, 1)) / DAY + 1;

/** Year and week. `first` is the first day of the week and `anchor` the day of January always in week 1. */
function week(d: Date, first: number, anchor: number): [year: number, week: number] {
  const startOf = (year: number) => {
    const day = Date.UTC(year, 0, anchor);
    return day - ((new Date(day).getUTCDay() - first + 7) % 7) * DAY;
  };
  const at = midnight(d);
  const y = d.getFullYear();
  const year = at >= startOf(y + 1) ? y + 1 : at < startOf(y) ? y - 1 : y;
  return [year, Math.floor((at - startOf(year)) / (7 * DAY)) + 1];
}
const isoWeek = (d: Date) => week(d, 1, 4);
/** Weeks start on Sunday in both languages of the app, as in moment. */
const localWeek = (d: Date) => week(d, 0, 1);

function ordinal(n: number, locale: string) {
  if (locale.startsWith("pt")) return `${n}º`;
  const tens = n % 100;
  return `${n}${tens > 10 && tens < 14 ? "th" : (["th", "st", "nd", "rd"][n % 10] ?? "th")}`;
}
function offset(d: Date, colon: string) {
  const min = -d.getTimezoneOffset();
  return `${min < 0 ? "-" : "+"}${pad(Math.floor(Math.abs(min) / 60))}${colon}${pad(Math.abs(min) % 60)}`;
}

export function formatMoment(date: Date, format: string, locale: string = i18n.global.locale.value): string {
  // Intl abbreviates with a full stop in Portuguese; moment does not.
  const name = (options: Intl.DateTimeFormatOptions) => date.toLocaleDateString(locale, options).replace(/\.$/, "");
  const hour = date.getHours();
  const values: Record<string, () => string | number> = {
    YYYY: () => pad(date.getFullYear(), 4),
    YY: () => pad(date.getFullYear() % 100),
    MMMM: () => name({ month: "long" }),
    MMM: () => name({ month: "short" }),
    MM: () => pad(date.getMonth() + 1),
    M: () => date.getMonth() + 1,
    Do: () => ordinal(date.getDate(), locale),
    DDDD: () => pad(dayOfYear(date), 3),
    DDD: () => dayOfYear(date),
    DD: () => pad(date.getDate()),
    D: () => date.getDate(),
    dddd: () => name({ weekday: "long" }),
    ddd: () => name({ weekday: "short" }),
    dd: () => name({ weekday: "short" }).slice(0, 2),
    d: () => date.getDay(),
    HH: () => pad(hour),
    H: () => hour,
    hh: () => pad(hour % 12 || 12),
    h: () => hour % 12 || 12,
    mm: () => pad(date.getMinutes()),
    m: () => date.getMinutes(),
    ss: () => pad(date.getSeconds()),
    s: () => date.getSeconds(),
    SSS: () => pad(date.getMilliseconds(), 3),
    A: () => (hour < 12 ? "AM" : "PM"),
    a: () => (hour < 12 ? "am" : "pm"),
    WW: () => pad(isoWeek(date)[1]),
    W: () => isoWeek(date)[1],
    GGGG: () => isoWeek(date)[0],
    ww: () => pad(localWeek(date)[1]),
    w: () => localWeek(date)[1],
    gggg: () => localWeek(date)[0],
    E: () => date.getDay() || 7,
    Q: () => Math.floor(date.getMonth() / 3) + 1,
    X: () => Math.floor(date.getTime() / 1000),
    x: () => date.getTime(),
    ZZ: () => offset(date, ""),
    Z: () => offset(date, ":"),
  };
  return format.replace(TOKEN, (token, literal: string | undefined) => literal ?? String(values[token]()));
}
