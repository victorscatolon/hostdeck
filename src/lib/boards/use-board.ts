/** One board on the screen: what was read, the refresh and the changes made here. */
import { computed, onScopeDispose, reactive, ref, shallowReactive, shallowRef, watch, type Ref } from "vue";
import { t } from "@/i18n";
import type { AppError } from "@/ipc/bindings/AppError";
import type { Board } from "@/ipc/bindings/Board";
import type { BoardLink } from "@/ipc/bindings/BoardLink";
import type { CardChange } from "@/ipc/bindings/CardChange";
import type { CardScope } from "@/ipc/bindings/CardScope";
import type { CardSummary } from "@/ipc/bindings/CardSummary";
import type { CardTarget } from "@/ipc/bindings/CardTarget";
import type { CardTransition } from "@/ipc/bindings/CardTransition";
import type { MoveRequest } from "@/ipc/bindings/MoveRequest";
import type { MoveStop } from "@/ipc/bindings/MoveStop";
import { boardCard, boardCardEdit, boardCards, boardMove, boardOpen, opCancel } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { newId } from "@/lib/layout";
import { useDocumentVisible, useRefreshClock } from "@/lib/observe/refresh";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";
import { mergeCards, pathOf, placeCard, putBack, replaceCard } from "./cards";

const EVERY = 60;
/** How long a change made here wins over an older list of the tool. */
const RECENT_MS = 30_000;

export const targetOf = (columnId: string, patch: Partial<CardTarget> = {}): CardTarget => ({ columnId, statusId: null, laneId: null, beforeId: null, afterId: null, ...patch });
/** What the tool asks to wait, in seconds, when there were too many requests. */
const waitOf = (e: AppError | null) => (e?.code === "rateLimited" ? Math.max(EVERY, Number.parseInt(e.detail ?? "", 10) || EVERY) : EVERY);

/** With `only`, just that card is read, and never the others of the board. */
export function useBoard(link: Ref<BoardLink | undefined>, visible: Ref<boolean>, only?: string) {
  const entities = useEntities();
  const ui = useUi();
  const board = shallowRef<Board | null>(null);
  const cards = shallowRef<CardSummary[]>([]);
  const scope = shallowRef<CardScope>({ type: "board" });
  const truncated = ref(false);
  const error = shallowRef<AppError | null>(null);
  const loading = ref(false);
  /** Last time everything was read. */
  const readAt = ref<number | null>(null);
  /** Cards with a change on the way. */
  const busy = shallowReactive(new Set<string>());
  const recent = new Set<string>();
  const timers = new Set<ReturnType<typeof setTimeout>>();
  let writes = 0;
  let current: { opId: string } | null = null;

  function touched(id: string) {
    recent.add(id);
    const timer = setTimeout(() => (recent.delete(id), timers.delete(timer)), RECENT_MS);
    timers.add(timer);
  }
  function cancel() {
    if (current) void opCancel(current.opId).catch(() => undefined);
    current = null;
    loading.value = false;
  }

  /** `columns: false` only reads the cards, which is what changes all the time. */
  async function load(columns: boolean) {
    const at = link.value;
    if (!at) return;
    cancel();
    const mine = (current = { opId: newId() });
    loading.value = true;
    const before = writes;
    try {
      const { accountId, boardId } = at;
      // One operation at a time: cancelling it stops whichever is running.
      const found = columns || !board.value ? await boardOpen(accountId, boardId, mine.opId) : board.value;
      if (current !== mine) return;
      const chosen = scope.value;
      if (chosen.type === "sprint" && !found.sprints.some((s) => s.id === chosen.sprintId)) scope.value = { type: "board" };
      const page = only !== undefined ? { cards: [(await boardCard(accountId, boardId, only, mine.opId)).summary], truncated: false } : await boardCards(accountId, boardId, scope.value, mine.opId);
      if (current !== mine) return;
      board.value = found;
      truncated.value = page.truncated;
      if (before !== writes) page.cards.forEach((c) => busy.has(c.id) && recent.add(c.id));
      cards.value = mergeCards(page.cards, cards.value, recent, busy);
      readAt.value = Date.now();
      error.value = null;
    } catch (e) {
      if (current === mine) error.value = toAppError(e);
    } finally {
      if (current === mine) {
        current = null;
        loading.value = false;
      }
    }
  }

  const documentVisible = useDocumentVisible();
  const active = computed(() => visible.value && documentVisible.value && !!link.value);
  const every = computed(() => waitOf(error.value));
  const clock = useRefreshClock(every, active, () => void (loading.value || load(false)));
  function refresh() {
    clock.restart();
    return load(true);
  }
  watch(
    () => link.value && `${link.value.accountId} ${link.value.boardId}`,
    (now) => {
      cancel();
      board.value = null;
      cards.value = [];
      readAt.value = null;
      error.value = null;
      scope.value = { type: "board" };
      if (now) void refresh();
    },
    { immediate: true },
  );

  const remember = (patch: Partial<BoardLink>) => {
    const now = link.value;
    if (!now || Object.entries(patch).every(([k, v]) => now[k as keyof BoardLink] === v)) return;
    void entities.save("boardLink", { ...now, ...patch }).catch(ui.fail);
  };
  function show(next: CardScope) {
    scope.value = next;
    cards.value = [];
    readAt.value = null;
    recent.clear();
    if (next.type === "sprint") remember({ lastSprintId: next.sprintId });
    clock.restart();
    return load(false);
  }

  /** What was answered about a card. It may no longer belong to what is on the screen. */
  function put(card: CardSummary) {
    touched(card.id);
    cards.value = cards.value.some((c) => c.id === card.id) ? replaceCard(cards.value, card) : [...cards.value, card];
  }
  function drop(id: string) {
    recent.delete(id);
    cards.value = cards.value.filter((c) => c.id !== id);
  }
  const said = (card: Pick<CardSummary, "key" | "title">) => card.key || card.title;

  /** The rest of a move that needs an answer. The card stays in the column where it stopped. */
  function goOn(card: CardSummary, request: MoveRequest, stop: MoveStop) {
    const at = link.value;
    if (!at) return;
    ui.open("boardMove", { link: at, card, request, stop, columns: board.value?.columns ?? [], onMoved: (now) => (now ? put(now) : void load(false)) });
  }

  async function move(id: string, target: CardTarget) {
    const at = link.value;
    const { columns } = board.value ?? { columns: [] };
    const card = cards.value.find((c) => c.id === id);
    if (!at || !card || busy.has(id)) return;
    const previous = cards.value[cards.value.indexOf(card) - 1]?.id ?? null;
    const request: MoveRequest = { cardId: id, target, fields: {}, allowDone: false, nextId: null };
    const undo = () => (cards.value = putBack(cards.value, card, previous));
    writes++;
    busy.add(id);
    cards.value = placeCard(cards.value, id, target, columns);
    try {
      const { card: now, steps, stop } = await boardMove(at.accountId, at.boardId, request);
      busy.delete(id);
      if (now) put(now);
      else void load(false);
      if (stop) goOn(now ?? card, request, stop);
      else if (steps.length > 1) showSteps(card, steps);
    } catch (e) {
      busy.delete(id);
      undo();
      ui.fail(e);
      // The answer may have been lost after the change.
      void load(false);
    } finally {
      busy.delete(id);
    }
  }
  const showSteps = (card: CardSummary, steps: CardTransition[]) => ui.ok(t("boards.move.walked", { card: said(card) }), pathOf(card.status.name, steps));

  /** Rejects when nothing was saved, for the field that was being edited to say so. */
  async function edit(card: CardSummary, change: CardChange) {
    const at = link.value;
    if (!at) return;
    writes++;
    busy.add(card.id);
    try {
      const now = await boardCardEdit(at.accountId, at.boardId, card.id, change);
      busy.delete(card.id);
      put(now);
      if (change.type === "sprint" && !inScope(change.id)) drop(card.id);
    } finally {
      busy.delete(card.id);
    }
  }
  /** Whether a card of this sprint is on the screen. */
  function inScope(sprintId: string | null) {
    const chosen = scope.value;
    if (chosen.type === "sprint") return sprintId === chosen.sprintId;
    if (chosen.type === "backlog") return sprintId === null;
    return !board.value?.activeOnly || board.value.sprints.some((s) => s.id === sprintId && s.state === "active");
  }

  onScopeDispose(() => {
    cancel();
    timers.forEach(clearTimeout);
  });
  return reactive({ link, board, cards, scope, truncated, error, loading, readAt, busy, load, refresh, show, put, drop, goOn, move, edit, inScope, remember });
}
export type BoardContext = ReturnType<typeof useBoard>;
