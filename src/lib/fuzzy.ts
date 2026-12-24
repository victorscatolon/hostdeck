const fold = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();

/** Pontua `query` como subsequência de `text`; 0 = não casa. Todos os termos precisam casar. */
export function score(query: string, text: string): number {
  const t = fold(text);
  let total = 1;
  for (const term of fold(query).split(/\s+/).filter(Boolean)) {
    const at = t.indexOf(term);
    if (at >= 0) {
      const boundary = at === 0 || /[^\p{L}\p{N}]/u.test(t[at - 1]);
      total += 100 + (boundary ? 50 : 0) - Math.min(at, 40);
      continue;
    }
    let pos = -1;
    let gaps = 0;
    for (const ch of term) {
      const next = t.indexOf(ch, pos + 1);
      if (next < 0) return 0;
      if (pos >= 0) gaps += next - pos - 1;
      pos = next;
    }
    // Letras muito espalhadas não são uma correspondência útil.
    if (gaps > term.length * 3) return 0;
    total += Math.max(1, 40 - gaps);
  }
  return total;
}

export const includes = (text: string, query: string) => fold(text).includes(fold(query.trim()));
