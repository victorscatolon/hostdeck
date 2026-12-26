/** Cards read outside of their boards: how they are grouped, searched and opened. */
import { openUrl } from "@tauri-apps/plugin-opener";
import { onScopeDispose, ref, shallowRef, watch } from "vue";
import type { FoundCard } from "@/ipc/bindings/FoundCard";
import { boardFind, boardLocate, opCancel } from "@/ipc/commands";
import { isCode } from "@/lib/errors";
import { leaves, newId } from "@/lib/layout";
import { byOrder } from "@/lib/order";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { dayOf } from "./cards";

export interface MyCard extends FoundCard {
  accountId: string;
}
export const cardKey = (c: MyCard) => `${c.accountId} ${c.card.id}`;

export const GROUPINGS = ["account", "due", "status"] as const;
export type Grouping = (typeof GROUPINGS)[number];
export const DUE_GROUPS = ["late", "today", "week", "later", "none"] as const;
export type DueGroup = (typeof DUE_GROUPS)[number];

const inDays = (now: Date, n: number) => dayOf(new Date(now.getFullYear(), now.getMonth(), now.getDate() + n));
export function dueGroup(due: string | null, now = new Date()): DueGroup {
  if (!due) return "none";
  const today = dayOf(now);
  return due < today ? "late" : due === today ? "today" : due <= inDays(now, 7) ? "week" : "later";
}
/** Today or tomorrow. */
export const isDueSoon = (due: string | null, now = new Date()) => !!due && due >= dayOf(now) && due <= inDays(now, 1);

/** In the order they are shown, without the empty ones. `accounts` gives the order of the accounts. */
export function groupCards(cards: readonly MyCard[], by: Grouping, accounts: readonly string[], now = new Date()): { id: string; cards: MyCard[] }[] {
  const groupOf = (c: MyCard) => (by === "account" ? c.accountId : by === "due" ? dueGroup(c.card.due, now) : c.card.status.category);
  const order: readonly string[] = by === "account" ? accounts : by === "due" ? DUE_GROUPS : ["doing", "toDo"];
  const byDue = (a: MyCard, b: MyCard) => (a.card.due ?? "9").localeCompare(b.card.due ?? "9") || (b.card.updatedMs ?? 0) - (a.card.updatedMs ?? 0);
  return order.map((id) => ({ id, cards: cards.filter((c) => groupOf(c) === id).sort(byDue) })).filter((g) => g.cards.length);
}

/** Opens a card in a tab of its own, or shows the one that is already open. */
export async function openFound({ accountId, card, boardId }: MyCard) {
  const tabs = useTabs();
  const open = tabs.tabs.flatMap((x) => leaves(x.root)).find((l) => l.pane.kind === "card" && l.pane.accountId === accountId && l.pane.cardId === card.id);
  if (open) return tabs.focusLeaf(open.id, true);
  let at = boardId;
  if (!at) {
    const known = useEntities().lists.boardLink.filter((l) => l.accountId === accountId);
    known.sort((a, b) => Number(b.favorite) - Number(a.favorite) || byOrder(a, b));
    try {
      at = await boardLocate(accountId, card.id, known.map((l) => l.boardId), newId());
    } catch (e) {
      // A project without any board: only the site can show it.
      if (isCode(e, "notFound") && card.url) return openUrl(card.url);
      throw e;
    }
  }
  tabs.open({ kind: "card", accountId, boardId: at, cardId: card.id, title: card.key || card.title });
}

export const MIN_SEARCH = 3;
const PAUSE = 400;
/** Asks every account after a pause in typing. Results never belong to another text. */
export function useCardSearch(text: () => string, enabled: () => boolean) {
  const entities = useEntities();
  const found = shallowRef<MyCard[]>([]);
  const searching = ref(false);
  /** Names of the accounts that did not answer. */
  const failed = shallowRef<string[]>([]);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let current: string[] = [];

  function stop() {
    clearTimeout(timer);
    for (const id of current) void opCancel(id).catch(() => undefined);
    current = [];
    searching.value = false;
  }
  async function ask(query: string) {
    const accounts = entities.lists.boardAccount;
    const mine = (current = accounts.map(() => newId()));
    await Promise.all(
      accounts.map(async ({ id: accountId, name }, i) => {
        try {
          const cards = await boardFind(accountId, query, mine[i]);
          if (current === mine) found.value = [...found.value, ...cards.map((c) => ({ ...c, accountId }))];
        } catch {
          if (current === mine) failed.value = [...failed.value, name];
        }
      }),
    );
    if (current !== mine) return;
    current = [];
    searching.value = false;
  }
  watch(
    () => (enabled() && entities.lists.boardAccount.length ? text().trim() : ""),
    (query) => {
      stop();
      found.value = [];
      failed.value = [];
      if (query.length < MIN_SEARCH) return;
      searching.value = true;
      timer = setTimeout(() => void ask(query), PAUSE);
    },
    { immediate: true, flush: "sync" },
  );
  onScopeDispose(stop);
  return { found, searching, failed };
}
