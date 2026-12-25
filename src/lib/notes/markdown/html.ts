/** Tags a note may use. Everything else, and any tag with attributes, is shown as text. */
const ALLOWED = new Set("b strong i em u s del ins sub sup kbd mark small br hr details summary p".split(" "));
const VOID = new Set(["br", "hr"]);
const BLOCK = new Set(["details", "summary", "p"]);

export type HtmlPiece = { type: "text"; text: string } | { type: "open" | "close" | "void"; tag: string; text: string };

/** Splits raw HTML in allowed tags and text. Comments disappear. */
export function htmlPieces(raw: string): HtmlPiece[] {
  const out: HtmlPiece[] = [];
  let at = 0;
  const text = (to: number) => {
    if (to > at) out.push({ type: "text", text: raw.slice(at, to) });
  };
  for (const m of raw.matchAll(/<!--[\s\S]*?(?:-->|$)|<(\/?)([a-z][a-z0-9]*)\s*(\/?)>/gi)) {
    const tag = (m[2] as string | undefined)?.toLowerCase();
    if (tag && !ALLOWED.has(tag)) continue;
    text(m.index);
    at = m.index + m[0].length;
    if (!tag) continue;
    if (VOID.has(tag)) out.push({ type: "void", tag, text: m[0] });
    else out.push({ type: m[1] ? "close" : "open", tag, text: m[0] });
  }
  text(raw.length);
  return out;
}
/** Change in the nesting of block tags, which may go on over the next blocks of Markdown. */
export const htmlDepth = (raw: string) =>
  htmlPieces(raw).reduce((n, p) => (p.type === "text" || !BLOCK.has(p.tag) ? n : p.type === "open" ? n + 1 : p.type === "close" ? n - 1 : n), 0);

const entities = new Map<string, string>();
/** `&amp;` and the like. The text is only an entity, checked here. */
export function decodeEntity(text: string): string {
  if (!/^&(#\d{1,7}|#x[\da-f]{1,6}|[a-z][a-z\d]*);$/i.test(text)) return text;
  let value = entities.get(text);
  if (value === undefined) entities.set(text, (value = new DOMParser().parseFromString(text, "text/html").documentElement.textContent || text));
  return value;
}
