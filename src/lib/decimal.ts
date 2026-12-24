/**
 * Comparação exata de números em texto. BIGINT e DECIMAL nunca passam por `Number`:
 * o valor vira sinal, posição da vírgula e dígitos significativos.
 */
export interface NumKey {
  /** -2 = -Infinity, 2 = Infinity, 3 = NaN (o PostgreSQL ordena NaN por último). */
  s: -2 | -1 | 0 | 1 | 2 | 3;
  /** Quantidade de dígitos antes da vírgula, com o expoente já aplicado. */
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
  // O expoente é um deslocamento pequeno (até 9 dígitos), não o valor em si.
  const exp = m[4] ? Number.parseInt(m[4], 10) : 0;
  return { s: m[1] === "-" ? -1 : 1, e: int.length - start + exp, d: all.slice(start, end) };
}

export function compareNumKeys(a: NumKey, b: NumKey): number {
  if (a.s !== b.s) return a.s < b.s ? -1 : 1;
  if (a.s === 0 || a.s === 2 || a.s === -2 || a.s === 3) return 0;
  // Sem zeros à esquerda nem à direita, a ordem lexicográfica dos dígitos é a numérica.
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
