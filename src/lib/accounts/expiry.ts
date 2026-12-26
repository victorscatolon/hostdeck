/** Days before the end from which the token is announced as about to expire. */
export const WARN_DAYS = 14;
export type ExpiryState = "none" | "ok" | "soon" | "expired";

const DAY = 86_400_000;

/** `date` is a day, `YYYY-MM-DD`: the token stops working when that day starts, in the most cautious reading. */
export function daysLeft(date: string, now = new Date()): number {
  const [y = NaN, m = NaN, d = NaN] = date.slice(0, 10).split("-").map(Number);
  // In UTC on both sides, so that a change of clock does not lose a day.
  return Math.round((Date.UTC(y, m - 1, d) - Date.UTC(now.getFullYear(), now.getMonth(), now.getDate())) / DAY);
}

export function expiryState(date: string | null, now = new Date()): ExpiryState {
  if (!date) return "none";
  const days = daysLeft(date, now);
  if (Number.isNaN(days)) return "none";
  return days <= 0 ? "expired" : days <= WARN_DAYS ? "soon" : "ok";
}

/** The day `YYYY-MM-DD` that many days ahead, here. */
export function dayFromNow(days: number, now = new Date()): string {
  return new Date(Date.UTC(now.getFullYear(), now.getMonth(), now.getDate() + days)).toISOString().slice(0, 10);
}
