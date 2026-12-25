/** The address and its parameters are the same thing shown twice: these functions keep them equal. */
import type { ApiParam } from "@/ipc/bindings/ApiParam";
import { emptyParam } from "./defaults";
import { variableTokens } from "./variables";

/** The same length, with the variables covered, so that `?` or `/` inside `{{…}}` do not count. */
const covered = (text: string) => {
  let out = text;
  for (const v of variableTokens(text)) out = out.slice(0, v.from) + "x".repeat(v.to - v.from) + out.slice(v.to);
  return out;
};
const outside = (text: string, encode: (part: string) => string) => {
  let out = "";
  let at = 0;
  for (const v of variableTokens(text)) {
    out += encode(text.slice(at, v.from)) + text.slice(v.from, v.to);
    at = v.to;
  }
  return out + encode(text.slice(at));
};
// Only what would change the meaning of the address: the core encodes the rest when sending.
const escape = (chars: RegExp) => (text: string) => outside(text, (p) => p.replace(chars, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase().padStart(2, "0")}`));
const encodeKey = escape(/[&#=\n\r]/g);
const encodeValue = escape(/[&#\n\r]/g);

const blank = (p: ApiParam) => !p.key && !p.value;
const inUrl = (p: ApiParam) => p.enabled && !blank(p);

export function joinUrl(url: string, query: readonly ApiParam[]): string {
  const text = query.filter(inUrl).map((p) => (p.value ? `${encodeKey(p.key)}=${encodeValue(p.value)}` : encodeKey(p.key))).join("&");
  return text ? `${url}?${text}` : url;
}

/** A fragment is never sent, so it only stays when there is no query. */
export function splitUrl(text: string): { url: string; query: { key: string; value: string }[] } {
  const flat = covered(text);
  const hash = flat.indexOf("#");
  const mark = flat.indexOf("?");
  if (mark < 0 || (hash >= 0 && hash < mark)) return { url: text, query: [] };
  const end = hash < 0 ? text.length : hash;
  const query: { key: string; value: string }[] = [];
  for (let from = mark + 1; from < end; ) {
    const next = flat.indexOf("&", from);
    const to = next < 0 || next > end ? end : next;
    const equals = flat.slice(from, to).indexOf("=");
    if (to > from) query.push(equals < 0 ? { key: text.slice(from, to), value: "" } : { key: text.slice(from, from + equals), value: text.slice(from + equals + 1, to) });
    from = to + 1;
  }
  return { url: text.slice(0, mark), query };
}

type Pair = { key: string; value: string };
const sameAs = (p: ApiParam, q: Pair) => encodeKey(p.key) === encodeKey(q.key) && encodeValue(p.value) === encodeValue(q.value);

/** Parameters after editing the address: keeps descriptions and the ones turned off, in their places. */
export function mergeQuery(current: readonly ApiParam[], parsed: readonly Pair[]): ApiParam[] {
  const live = current.filter(inUrl);
  const from = new Array<ApiParam | undefined>(parsed.length);
  let head = 0;
  while (head < live.length && head < parsed.length && sameAs(live[head], parsed[head])) from[head] = live[head++];
  let tail = 0;
  while (tail < live.length - head && tail < parsed.length - head && sameAs(live[live.length - 1 - tail], parsed[parsed.length - 1 - tail])) {
    from[parsed.length - 1 - tail] = live[live.length - 1 - tail];
    tail++;
  }
  const left = live.slice(head, live.length - tail);
  const paired = left.length === parsed.length - head - tail;
  for (let i = head; i < parsed.length - tail; i++) {
    const at = paired ? 0 : left.findIndex((p) => encodeKey(p.key) === encodeKey(parsed[i].key));
    if (at >= 0) from[i] = left.splice(at, 1)[0];
  }
  const kept = new Set(from);
  const after = new Map<ApiParam | null, ApiParam[]>();
  let anchor: ApiParam | null = null;
  for (const p of current) {
    if (!inUrl(p)) after.set(anchor, [...(after.get(anchor) ?? []), p]);
    else if (kept.has(p)) anchor = p;
  }
  const out = [...(after.get(null) ?? [])];
  parsed.forEach((q, i) => {
    const old = from[i];
    out.push(!old ? emptyParam(q.key, q.value) : sameAs(old, q) ? old : { ...old, ...q });
    if (old) out.push(...(after.get(old) ?? []));
  });
  return out;
}

/** Names of `/:name`, in order and without repeating. */
export function pathNames(url: string): string[] {
  const flat = covered(url);
  const path = /^[^?#]*/.exec(flat)![0];
  return [...new Set([...path.matchAll(/\/:([A-Za-z_][\w-]*)/g)].map((m) => m[1]))];
}
/** Values follow the names. Renaming a single one keeps what it had. */
export function syncPathVars(current: readonly ApiParam[], names: readonly string[]): ApiParam[] {
  const old = new Map(current.map((p) => [p.key, p]));
  const lost = current.filter((p) => !names.includes(p.key));
  const added = names.filter((n) => !old.has(n));
  const renamed = lost.length === 1 && added.length === 1 && current.length === names.length ? lost[0] : null;
  return names.map((key) => old.get(key) ?? (renamed && key === added[0] ? { ...renamed, key } : emptyParam(key)));
}

/** Name for a request without one. */
export const shortUrl = (url: string) => url.replace(/^(\{\{[^{}]*\}\}|[a-z][a-z\d+.-]*:\/\/[^/?#]*)(?=\/)/i, "") || url;
