import { computed, type Ref } from "vue";
import { t } from "@/i18n";
import { PERIODS, REFRESH_SECS } from "./refresh";

export const periodLabel = (minutes: number): string => {
  if (minutes % 1440 === 0) return t("observe.dashboard.lastDays", { n: minutes / 1440 }, minutes / 1440);
  return minutes % 60 === 0 ? t("observe.dashboard.lastHours", { n: minutes / 60 }, minutes / 60) : t("observe.dashboard.lastMinutes", { n: minutes }, minutes);
};
export const refreshLabel = (secs: number): string => {
  if (!secs) return t("observe.dashboard.manual");
  return secs % 60 ? t("observe.dashboard.everySecs", { n: secs }, secs) : t("observe.dashboard.everyMinutes", { n: secs / 60 }, secs / 60);
};
/** An imported dashboard may bring a value that is not in the list. */
const withCurrent = (list: readonly number[], now: number) => (list.includes(now) ? list : [...list, now].sort((a, b) => a - b));
export const periodOptions = (now: Ref<number>) => computed(() => withCurrent(PERIODS, now.value).map((n) => ({ value: String(n), label: periodLabel(n) })));
export const refreshOptions = (now: Ref<number>) => computed(() => withCurrent(REFRESH_SECS, now.value).map((n) => ({ value: String(n), label: refreshLabel(n) })));
