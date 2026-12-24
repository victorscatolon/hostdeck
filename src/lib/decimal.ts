/**
 * Exact comparison of numbers in text. BIGINT and DECIMAL never go through `Number`:
 * the value becomes sign, position of the decimal point and significant digits.
 */
export interface NumKey {
  /** -2 = -Infinity, 2 = Infinity, 3 = NaN (PostgreSQL sorts NaN last). */
  s: -2 | -1 | 0 | 1 | 2 | 3;
  /** Number of digits before the decimal point, with the exponent already applied. */
  e: number;
  d: string;
}

const NUM = /^\s*([+-]?)(\d*)(?:\.(\d*))?(?:[eE]([+-]?\d{1,9}))?\s*$/;

export function parseNum(text: string): NumKey | null {
  const m = NUM.exec(text);
  if (!m || !(m[2] || m[3])) {
    const t = text.trim().toLowerCase();
    if (t === "nan") return { s: 3, e: 0, d: "" };
    if (/^\+?inf(inity)?$/.test(t)) return { s: 2, e: 0, d: "" };
    if (/^-inf(inity)?$/.test(t)) return { s: -2, e: 0, d: "" };
    return null;
  }
  const int = m[2] ?? "";
  const all = int + (m[3] ?? "");
  let start = 0;
  while (start < all.length && all[start] === "0") start++;
  let end = all.length;
  while (end > start && all[end - 1] === "0") end--;
  if (start === end) return { s: 0, e: 0, d: "" };
  // The exponent is a small shift (up to 9 digits), not the value itself.
  const exp = m[4] ? Number.parseInt(m[4], 10) : 0;
  return { s: m[1] === "-" ? -1 : 1, e: int.length - start + exp, d: all.slice(start, end) };
}

export function compareNumKeys(a: NumKey, b: NumKey): number {
  if (a.s !== b.s) return a.s < b.s ? -1 : 1;
  if (a.s === 0 || a.s === 2 || a.s === -2 || a.s === 3) return 0;
  // Without leading or trailing zeros, the lexicographic order of the digits is the numeric one.
  const mag = a.e !== b.e ? (a.e < b.e ? -1 : 1) : a.d === b.d ? 0 : a.d < b.d ? -1 : 1;
  return a.s === 1 ? mag : mag === 0 ? 0 : -mag;
}

export function compareNumText(a: string, b: string): number {
  const x = parseNum(a);
  const y = parseNum(b);
  if (x && y) return compareNumKeys(x, y);
  if (x) return -1;
  if (y) return 1;
  return a < b ? -1 : a > b ? 1 : 0;
}
