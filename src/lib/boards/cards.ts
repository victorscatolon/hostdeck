/** What the board does with the cards it has: grouping, filters, positions and joining what came from the tool. */
import type { Board } from "@/ipc/bindings/Board";
import type { BoardColumn } from "@/ipc/bindings/BoardColumn";
import type { BoardLane } from "@/ipc/bindings/BoardLane";
import type { BoardLink } from "@/ipc/bindings/BoardLink";
import type { CardSummary } from "@/ipc/bindings/CardSummary";
import type { CardTarget } from "@/ipc/bindings/CardTarget";
import type { CardTransition } from "@/ipc/bindings/CardTransition";
import type { Sprint } from "@/ipc/bindings/Sprint";

export interface CardFilter {
  text: string;
  /** Id of the person, `ME` or `NOBODY`. Empty is everyone. */
  who: string;
  label: string;
  type: string;
  flagged: boolean;
}
export const ME = "\u0001me";
export const NOBODY = "\u0001nobody";
export const noFilter = (): CardFilter => ({ text: "", who: "", label: "", type: "", flagged: false });
export const isFiltering = (f: CardFilter) => !!(f.text.trim() || f.who || f.label || f.type || f.flagged);

const plain = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
export function matches(card: CardSummary, filter: CardFilter, me: string | null): boolean {
  if (filter.flagged && !card.flagged) return false;
  if (filter.type && card.cardType?.id !== filter.type) return false;
  if (filter.label && !card.labels.some((l) => l.id === filter.label)) return false;
  if (filter.who === NOBODY ? card.assignees.length : filter.who && !card.assignees.some((a) => a.id === (filter.who === ME ? me : filter.who))) return false;
  const words = plain(filter.text).split(/\s+/).filter(Boolean);
  if (!words.length) return true;
  const text = plain([card.key, card.title, card.parent?.name, ...card.labels.map((l) => l.name), ...card.assignees.map((a) => a.name)].join(" "));
  return words.every((w) => text.includes(w));
}

/** Cards of each column, in order. Those in no column are under `""`. */
export function byColumn(cards: CardSummary[], columns: BoardColumn[]): Map<string, CardSummary[]> {
  const map = new Map<string, CardSummary[]>(columns.map((c) => [c.id, []]));
  for (const card of cards) {
    const id = card.columnId !== null && map.has(card.columnId) ? card.columnId : "";
    const list = map.get(id);
    if (list) list.push(card);
    else map.set(id, [card]);
  }
  return map;
}

export interface LaneGroup {
  /** `null` when the board has no lanes. */
  id: string | null;
  name: string;
  cards: CardSummary[];
}
/** Cards of one column in each lane. The first lane also has the cards that say none. */
export function byLane(cards: CardSummary[], lanes: BoardLane[]): LaneGroup[] {
  if (!lanes.length) return [{ id: null, name: "", cards }];
  return lanes.map((l) => ({ id: l.id, name: l.name, cards: cards.filter((c) => laneOf(c, lanes) === l.id) }));
}
export const laneOf = (card: CardSummary, lanes: BoardLane[]) => (lanes.some((l) => l.id === card.laneId) ? card.laneId : (lanes.at(0)?.id ?? null));

/** What to add and to take off, so that what someone else changed meanwhile is kept. */
export const difference = (before: { id: string }[], after: { id: string }[]) => ({
  add: after.filter((a) => !before.some((b) => b.id === a.id)).map((a) => a.id),
  remove: before.filter((b) => !after.some((a) => a.id === b.id)).map((b) => b.id),
});

/** Neighbours for the tool, which only needs one. `list` is the column without the card. */
export function neighbours(list: CardSummary[], beforeId: string | null): Pick<CardTarget, "beforeId" | "afterId"> {
  if (beforeId) return { beforeId, afterId: null };
  return { beforeId: null, afterId: list.at(-1)?.id ?? null };
}

/** The card already in its new place, before the tool answers. */
export function placeCard(cards: CardSummary[], id: string, target: CardTarget, columns: BoardColumn[]): CardSummary[] {
  const card = cards.find((c) => c.id === id);
  if (!card) return cards;
  const { statuses } = columns.find((c) => c.id === target.columnId) ?? { statuses: [] };
  const status = statuses.find((s) => s.id === target.statusId) ?? statuses.find((s) => s.id === card.status.id) ?? statuses.at(0) ?? card.status;
  const moved = { ...card, columnId: target.columnId, laneId: target.laneId ?? card.laneId, status };
  const rest = cards.filter((c) => c.id !== id);
  const before = target.beforeId ? rest.findIndex((c) => c.id === target.beforeId) : -1;
  const after = target.afterId ? rest.findIndex((c) => c.id === target.afterId) : -1;
  const at = before >= 0 ? before : after >= 0 ? after + 1 : target.beforeId || target.afterId ? rest.length : cards.indexOf(card);
  return [...rest.slice(0, at), moved, ...rest.slice(at)];
}
/** Back to where it was; the others may have changed meanwhile. `previous` is the card that came right before it. */
export function putBack(cards: CardSummary[], card: CardSummary, previous: string | null): CardSummary[] {
  const rest = cards.filter((c) => c.id !== card.id);
  const at = previous === null ? 0 : rest.findIndex((c) => c.id === previous) + 1;
  return [...rest.slice(0, at), card, ...rest.slice(at)];
}
export const replaceCard = (cards: CardSummary[], card: CardSummary) => cards.map((c) => (c.id === card.id ? card : c));

/**
 * What came from the tool, over what was here. The lists of the tools can take some seconds to show a change
 * just made: `recent` has the cards written here a moment ago, and `busy` the ones being written.
 */
export function mergeCards(found: CardSummary[], local: CardSummary[], recent: ReadonlySet<string>, busy: ReadonlySet<string>): CardSummary[] {
  const mine = new Map(local.map((c) => [c.id, c]));
  const ids = new Set(found.map((c) => c.id));
  const merged = found.map((card) => {
    const here = mine.get(card.id);
    if (!here) return card;
    if (busy.has(card.id)) return here;
    return recent.has(card.id) && (here.updatedMs ?? 0) > (card.updatedMs ?? 0) ? here : card;
  });
  const missing = local.filter((c) => !ids.has(c.id) && (busy.has(c.id) || recent.has(c.id)));
  return missing.length ? [...merged, ...missing] : merged;
}

export interface SprintChoice {
  /** `null` is the backlog. */
  id: string | null;
  /** The one used last is gone, usually because it was closed. */
  lost: boolean;
}
/** Where a new card goes: the sprint on the screen, the last one chosen, the active one, or the backlog. */
export function sprintForNew(sprints: Sprint[], shown: string | null, link: Pick<BoardLink, "lastSprintId">): SprintChoice {
  if (shown && sprints.some((s) => s.id === shown)) return { id: shown, lost: false };
  const last = link.lastSprintId;
  if (last && sprints.some((s) => s.id === last)) return { id: last, lost: false };
  return { id: sprints.find((s) => s.state === "active")?.id ?? null, lost: !!last };
}

/** Where a card can be sent from a menu: a column with several statuses offers each one. */
export function destinations(board: Board, card: CardSummary) {
  return board.columns.flatMap((c): { columnId: string; statusId: string | null; column: string; status: string | null }[] => {
    if (c.statuses.length <= 1) return c.statuses.length && c.id !== card.columnId ? [{ columnId: c.id, statusId: null, column: c.name, status: null }] : [];
    return c.statuses.filter((s) => s.id !== card.status.id).map((s) => ({ columnId: c.id, statusId: s.id, column: c.name, status: s.name }));
  });
}

/** `To do → Doing → Done`. */
export const pathOf = (from: string, steps: CardTransition[]) => [from, ...steps.map((s) => s.to.name)].filter(Boolean).join(" → ");
export const initials = (name: string) => {
  const words = name.trim().split(/\s+/).filter(Boolean);
  const letters = [words.at(0) ?? "?", ...(words.length > 1 ? [words.at(-1)!] : [])];
  // By code point: a name may start with an emoji.
  return letters.map((w) => String.fromCodePoint(w.codePointAt(0)!)).join("").toUpperCase();
};

/** The colours of the tools are many and not made for our themes: each one becomes the closest of the palette. */
const HUES: Record<string, string> = { green: "green", lime: "olive", yellow: "olive", orange: "olive", red: "pink", pink: "pink", purple: "indigo", blue: "blue", sky: "cyan", teal: "cyan", black: "slate" };
export function labelColor(color: string | null): string | null {
  if (!color) return null;
  const name = HUES[color.split("_")[0]];
  if (name) return `var(--tag-${name})`;
  const hex = /^#?([\da-f]{2})([\da-f]{2})([\da-f]{2})$/i.exec(color);
  if (!hex) return null;
  const [r, g, b] = hex.slice(1).map((x) => parseInt(x, 16));
  const max = Math.max(r, g, b);
  const range = max - Math.min(r, g, b);
  if (range < 24) return "var(--tag-slate)";
  const hue = (60 * (max === r ? (g - b) / range : max === g ? 2 + (b - r) / range : 4 + (r - g) / range) + 360) % 360;
  const at = [[20, "pink"], [75, "olive"], [165, "green"], [200, "cyan"], [230, "blue"], [290, "indigo"]] as const;
  return `var(--tag-${at.find(([to]) => hue < to)?.[1] ?? "pink"})`;
}

export const dayOf = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
export const isLate = (card: Pick<CardSummary, "due" | "status">, now = new Date()) => !!card.due && card.status.category !== "done" && card.due < dayOf(now);
