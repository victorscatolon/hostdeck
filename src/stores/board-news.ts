/** My cards and what others did in them, in every account. Only in memory: it is dropped when the vault locks. */
import { defineStore } from "pinia";
import { computed, effectScope, ref, shallowReactive, shallowRef, watch, type EffectScope } from "vue";
import { t } from "@/i18n";
import type { BoardInbox } from "@/ipc/bindings/BoardInbox";
import type { CardNews } from "@/ipc/bindings/CardNews";
import { boardInbox } from "@/ipc/commands";
import { isDueSoon, openFound, type MyCard } from "@/lib/boards/found";
import { useLoad } from "@/lib/forge/load";
import { announce, onNoticeOpen } from "@/lib/notifications";
import { useDocumentVisible, useRefreshClock } from "@/lib/observe/refresh";
import { useEntities } from "./entities";
import { usePrefs } from "./prefs";
import { useTabs } from "./tabs";
import { useVault } from "./vault";

const ON_SCREEN_SECS = 60;
const BACKGROUND_SECS = 180;
/** How many turns an account that does not answer is left alone, at most. */
const MAX_SKIPPED = 4;
const MAX_NEWS = 100;

export type BoardsView = "boards" | "mine" | "news";
export interface NewsItem extends CardNews {
  accountId: string;
  read: boolean;
}
type Watched = { scope: EffectScope; key: string; failures: number; skip: number; seen: Set<string> } & ReturnType<typeof useLoad<BoardInbox>>;

export const useBoardNews = defineStore("boardNews", () => {
  const entities = useEntities();
  const vault = useVault();
  const prefs = usePrefs();
  const windowVisible = useDocumentVisible();
  const watched = shallowReactive(new Map<string, Watched>());
  const news = shallowRef<NewsItem[]>([]);
  /** Part of the page of boards on the screen. */
  const view = ref<BoardsView>("boards");
  const viewers = ref(0);

  function follow(id: string, key: string) {
    const scope = effectScope(true);
    const load = scope.run(() => useLoad((_, opId): Promise<BoardInbox> => boardInbox(id, watched.get(id)?.data.value?.mark ?? null, opId)))!;
    watched.set(id, { scope, key, failures: 0, skip: 0, seen: new Set(), ...load });
    void ask(id, true);
  }
  function drop(id: string) {
    watched.get(id)?.scope.stop();
    watched.delete(id);
    news.value = news.value.filter((n) => n.accountId !== id);
  }

  const isOpen = (c: { card: { status: { category: string } } }) => c.card.status.category !== "done";
  function dueOf(inbox: BoardInbox): CardNews[] {
    return inbox.cards
      .filter((c) => isOpen(c) && isDueSoon(c.card.due))
      .map((c) => ({ id: `${c.card.id}:due:${c.card.due}`, kind: "due", card: c, author: { id: "", name: "", avatarUrl: null, mention: "" }, atMs: Date.now(), status: "" }));
  }
  /** `first`: the starting point of the account, which goes to the list but is not announced. */
  function tell(id: string, one: Watched, first: boolean) {
    const inbox = one.data.value!;
    const account = entities.lists.boardAccount.find((a) => a.id === id);
    const fresh = [...inbox.news, ...dueOf(inbox)].filter((n) => !one.seen.has(n.id));
    fresh.forEach((n) => one.seen.add(n.id));
    const off = prefs.value.boardNoticesOff;
    const wanted = account?.quiet ? [] : fresh.filter((n) => !off.includes(n.kind));
    if (!wanted.length) return;
    const items = wanted.map((n): NewsItem => ({ ...n, accountId: id, read: false }));
    news.value = [...items, ...news.value].sort((a, b) => (b.atMs ?? 0) - (a.atMs ?? 0)).slice(0, MAX_NEWS);
    if (first) return;
    const notices = items.map((n) => ({ title: t(`boards.news.title.${n.kind}`), subject: [n.card.card.key, n.card.place].filter(Boolean).join(" · "), detail: n.card.card.title, item: JSON.stringify([id, n.id]) }));
    void announce("boards", notices, (n) => t("boards.news.summary", { n }));
  }
  async function ask(id: string, auto: boolean) {
    const one = watched.get(id);
    if (!one) return;
    if (auto && one.skip > 0) {
      one.skip--;
      return;
    }
    const before = one.data.value;
    await one.load(auto);
    if (watched.get(id) !== one) return;
    if (one.data.value && one.data.value !== before) tell(id, one, !before);
    one.failures = one.error.value ? one.failures + 1 : 0;
    one.skip = Math.min(MAX_SKIPPED, Math.max(0, one.failures - 1));
  }
  const refresh = (auto = false) => Promise.all([...watched.keys()].map((id) => ask(id, auto)));

  // Another address or token starts over; a new name, or being quiet, does not.
  watch(
    () => (vault.ready ? entities.lists.boardAccount.map((a) => [a.id, JSON.stringify([a.tool, a.url, a.username, a.secretId, a.apiKey])] as const) : []),
    (accounts) => {
      const now = new Map(accounts);
      for (const [id, one] of [...watched]) if (now.get(id) !== one.key) drop(id);
      for (const [id, key] of now) if (!watched.has(id)) follow(id, key);
    },
    { immediate: true },
  );
  const seconds = computed(() => (viewers.value > 0 && windowVisible.value ? ON_SCREEN_SECS : BACKGROUND_SECS));
  useRefreshClock(seconds, computed(() => watched.size > 0), () => void refresh(true));

  const cards = computed<MyCard[]>(() => [...watched].flatMap(([accountId, one]) => (one.data.value?.cards ?? []).filter(isOpen).map((c) => ({ ...c, accountId }))));
  const truncated = computed(() => [...watched].filter(([, one]) => one.data.value?.truncated).map(([id]) => id));
  const waiting = computed(() => [...watched.values()].some((w) => !w.data.value && !w.error.value));
  const busy = computed(() => [...watched.values()].some((w) => w.busy.value));
  const errorOf = (id: string) => watched.get(id)?.error.value ?? null;

  const unread = computed(() => news.value.filter((n) => !n.read).length);
  const markRead = (which: (n: NewsItem) => boolean = () => true) => (news.value = news.value.map((n) => (n.read || !which(n) ? n : { ...n, read: true })));
  function open(item: NewsItem) {
    // The card shows everything that happened in it.
    markRead((n) => n.accountId === item.accountId && n.card.card.id === item.card.card.id);
    return openFound({ ...item.card, accountId: item.accountId });
  }
  onNoticeOpen("boards", (key) => {
    const [accountId, id] = key ? (JSON.parse(key) as [string, string]) : [];
    const item = news.value.find((n) => n.accountId === accountId && n.id === id);
    if (item) return open(item);
    view.value = "news";
    useTabs().openSingleton("boards");
  });

  /** To be called when the cards or the news appear; returns how to say they went away. */
  function show() {
    viewers.value++;
    let left = false;
    return () => {
      if (!left) viewers.value--;
      left = true;
    };
  }
  return { view, cards, truncated, waiting, busy, news, unread, errorOf, refresh, ask, markRead, open, show };
});
