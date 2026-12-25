/** Order chosen by hand in the groups of the side bar. */
export interface Ordered {
  id: string;
  name: string;
  /** 0 is none. */
  sort: number;
}
const byName = (a: Ordered, b: Ordered) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" });
/** Those without an order, such as new ones, come last, by name. */
export const byOrder = (a: Ordered, b: Ordered) => bySort(a, b) || byName(a, b);
/** Keeps the order they came in where there is none chosen. */
export const bySort = (a: { sort?: number }, b: { sort?: number }) => (a.sort && b.sort ? a.sort - b.sort : a.sort ? -1 : b.sort ? 1 : 0);

/**
 * What changes for `id` to go right before `before`, or to the end. `others` are its neighbours in the new
 * place, in order and without it. Only those above it need an order of their own; `id` is the last of the list.
 */
export function placeBefore(others: Ordered[], id: string, before: string | null): { id: string; sort: number }[] {
  const found = before === null ? -1 : others.findIndex((o) => o.id === before);
  const at = found < 0 ? others.length : found;
  const out: { id: string; sort: number }[] = [];
  let last = 0;
  for (const o of others.slice(0, at)) {
    const sort = o.sort || Math.floor(last) + 1;
    if (!o.sort) out.push({ id: o.id, sort });
    last = sort;
  }
  const next = others[at]?.sort;
  const sort = next ? (last + next) / 2 : Math.floor(last) + 1;
  if (sort > last && (!next || sort < next)) return [...out, { id, sort }];
  // No number fits between the two, or they are the same.
  const all = others.map((o, i) => ({ id: o.id, before: o.sort, sort: i < at ? i + 1 : i + 2 }));
  return [...all.filter((o) => o.sort !== o.before).map((o) => ({ id: o.id, sort: o.sort })), { id, sort: at + 1 }];
}
