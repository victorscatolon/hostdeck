/* eslint-disable @typescript-eslint/only-throw-error -- the format of the errors of the core */
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { mount, type VueWrapper } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { effectScope, nextTick, ref } from "vue";
import { boardEntities, boardsMock } from "../../dev/mock/boards";
import CommandPalette from "@/components/CommandPalette.vue";
import NavRail from "@/components/NavRail.vue";
import BranchDialog from "@/dialogs/boards/BranchDialog.vue";
import SettingsDialog from "@/dialogs/boards/SettingsDialog.vue";
import { i18n } from "@/i18n";
import type { BoardInbox } from "@/ipc/bindings/BoardInbox";
import type { CardNews } from "@/ipc/bindings/CardNews";
import type { CardSummary } from "@/ipc/bindings/CardSummary";
import type { FoundCard } from "@/ipc/bindings/FoundCard";
import { branchName, folderOf, projectOf, slug } from "@/lib/boards/branch";
import { dayOf } from "@/lib/boards/cards";
import { dueGroup, groupCards, isDueSoon, openFound, useCardSearch, type MyCard } from "@/lib/boards/found";
import { leaves } from "@/lib/layout";
import { noticeClicked } from "@/lib/notifications";
import { useBoardNews } from "@/stores/board-news";
import { useEntities } from "@/stores/entities";
import { usePrefs } from "@/stores/prefs";
import { useTabs } from "@/stores/tabs";
import { useVault } from "@/stores/vault";
import BoardsView from "@/views/boards/BoardsView.vue";
import CardPane from "@/views/boards/CardPane.vue";

type Args = Record<string, unknown>;
let calls: [string, Args][];
let handlers: Record<string, (a: Args) => unknown>;
const open: (() => void)[] = [];
const global = { plugins: [i18n] };
const sent = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);
const until = <T>(check: () => T) => vi.waitFor(check, { timeout: 5000, interval: 20 });

beforeEach(() => {
  setActivePinia(createPinia());
  i18n.global.locale.value = "en";
  localStorage.clear();
  calls = [];
  handlers = {};
  const core = boardsMock({
    fail: (code, message = "", detail = null) => {
      throw { code, message, detail };
    },
  }) as Record<string, (a: Args) => unknown>;
  mockIPC(async (cmd, args) => {
    const a = JSON.parse(JSON.stringify(args ?? {})) as Args;
    calls.push([cmd, a]);
    const run = handlers[cmd] ?? core[cmd];
    return run ? structuredClone(await run(a)) : null;
  });
  const entities = useEntities();
  Object.assign(entities.lists, boardEntities());
  entities.loaded = true;
  useVault().status = { state: "unlocked", keychainAvailable: false, keychainEnabled: false };
});
afterEach(() => {
  open.splice(0).forEach((close) => close());
  document.body.innerHTML = "";
  vi.restoreAllMocks();
  clearMocks();
});

const card = (id: string, patch: Partial<CardSummary> = {}): FoundCard => ({
  card: { id, key: id, title: `Card ${id}`, url: null, cardType: null, columnId: null, laneId: null, status: { id: "1", name: "To do", category: "toDo" }, assignees: [], labels: [], priority: null, due: null, flagged: false, sprintId: null, parent: null, updatedMs: 1, ...patch },
  boardId: null,
  place: "Shop",
});
const news = (id: string, kind: CardNews["kind"] = "commented"): CardNews => ({ id, kind, card: card("AB-1"), author: { id: "u2", name: "Bea", avatarUrl: null, mention: "" }, atMs: 5, status: "" });
const inbox = (cards: FoundCard[], list: CardNews[] = []): BoardInbox => ({ cards, truncated: false, news: list, mark: { cards: {}, atMs: 7 } });
const day = (n: number) => dayOf(new Date(Date.now() + n * 86_400_000));

describe("my cards", () => {
  const now = new Date(2026, 11, 26);
  const mine = (accountId: string, id: string, patch: Partial<CardSummary> = {}): MyCard => ({ ...card(id, patch), accountId });
  it("are grouped in a useful order, without empty groups", () => {
    const cards = [mine("b", "1", { due: "2027-01-02" }), mine("a", "2"), mine("a", "3", { due: "2026-12-20" }), mine("a", "4", { due: "2027-01-03", status: { id: "2", name: "Doing", category: "doing" } })];
    const ids = (by: "account" | "due" | "status") => groupCards(cards, by, ["a", "b"], now).map((g) => `${g.id}:${g.cards.map((c) => c.card.id).join("")}`);
    expect(ids("account")).toEqual(["a:342", "b:1"]);
    expect(ids("due")).toEqual(["late:3", "week:1", "later:4", "none:2"]);
    expect(ids("status")).toEqual(["doing:4", "toDo:312"]);
    expect([dueGroup("2026-12-26", now), isDueSoon("2026-12-27", now), isDueSoon("2026-12-28", now), isDueSoon("2026-12-25", now), isDueSoon(null, now)]).toEqual(["today", true, false, false, false]);
  });
  it("open in one tab each, in a board where they can be read", async () => {
    const tabs = useTabs();
    await openFound(mine("ba-jira", "SHOP-41"));
    expect(sent("board_locate")).toMatchObject([{ accountId: "ba-jira", cardId: "SHOP-41", preferred: ["7"] }]);
    const pane = leaves(tabs.active.root)[0].pane;
    expect(pane).toEqual({ kind: "card", accountId: "ba-jira", boardId: "7", cardId: "SHOP-41", title: "SHOP-41" });
    const { length } = tabs.tabs;
    await openFound(mine("ba-jira", "SHOP-41"));
    expect(tabs.tabs).toHaveLength(length);
    // Trello already says the board.
    await openFound({ ...mine("ba-trello", "t-1"), boardId: "t1" });
    expect(sent("board_locate")).toHaveLength(1);
  });
  it("without a board go to the browser", async () => {
    handlers.board_locate = () => {
      throw { code: "notFound", message: "board", detail: null };
    };
    await openFound(mine("ba-jira", "X-1", { url: "https://shop.example.com/browse/X-1" }));
    expect(sent("plugin:opener|open_url")).toMatchObject([{ url: "https://shop.example.com/browse/X-1" }]);
    await expect(openFound(mine("ba-jira", "X-2"))).rejects.toMatchObject({ code: "notFound" });
  });
});

describe("the news", () => {
  const only = (id = "ba-jira") => {
    const { lists } = useEntities();
    lists.boardAccount = lists.boardAccount.filter((a) => a.id === id);
  };
  const shown = () => sent("notification_show").map((a) => a.notice as { title: string; body: string; target: string });
  beforeEach(() => {
    only();
    vi.spyOn(document, "hasFocus").mockReturnValue(false);
  });
  it("start in silence, and then are told once", async () => {
    const answers = [inbox([card("AB-1", { due: day(1) })]), inbox([card("AB-1", { due: day(1) })], [news("n1")]), inbox([], [news("n1")])];
    handlers.board_inbox = () => answers.shift();
    const store = useBoardNews();
    await until(() => expect(store.news.map((n) => n.kind)).toEqual(["due"]));
    expect(sent("board_inbox")[0]).toMatchObject({ accountId: "ba-jira", mark: null });
    expect(shown()).toEqual([]);
    await store.refresh();
    expect(sent("board_inbox")[1]).toMatchObject({ mark: { atMs: 7 } });
    await until(() => expect(shown()).toHaveLength(1));
    // The title was written by other people, so it only goes along if the user wants it.
    expect(shown()[0]).toMatchObject({ title: "New comment in your card", body: "AB-1 · Shop" });
    await store.refresh();
    expect(store.unread).toBe(2);
    expect(shown()).toHaveLength(1);
  });
  it("respect what was turned off, by kind and by account", async () => {
    usePrefs().value.boardNoticesOff = ["commented", "due"];
    const answers = [inbox([card("AB-1", { due: day(0) })]), inbox([], [news("n1"), news("n2", "mentioned")]), inbox([], [news("n3", "mentioned")])];
    handlers.board_inbox = () => answers.shift();
    const store = useBoardNews();
    await until(() => expect(store.waiting).toBe(false));
    await store.refresh();
    expect(store.news.map((n) => n.id)).toEqual(["n2"]);
    const { lists } = useEntities();
    lists.boardAccount = lists.boardAccount.map((a) => ({ ...a, quiet: true }));
    await nextTick();
    await store.refresh();
    expect(store.news.map((n) => n.id)).toEqual(["n2"]);
  });
  it("open the card from the notification, and count it as read", async () => {
    const answers = [inbox([]), inbox([], [news("n1"), news("n2", "moved")])];
    handlers.board_inbox = () => answers.shift();
    const store = useBoardNews();
    await until(() => expect(store.waiting).toBe(false));
    await store.refresh();
    await until(() => expect(shown()).toHaveLength(2));
    noticeClicked(shown()[0].target);
    await until(() => expect(leaves(useTabs().active.root)[0].pane).toMatchObject({ kind: "card", cardId: "AB-1" }));
    expect(store.unread).toBe(0);
  });
  it("keep the cards when an account stops answering, and forget everything with the vault locked", async () => {
    handlers.board_inbox = () => inbox([card("AB-1"), card("AB-2", { status: { id: "5", name: "Done", category: "done" } })]);
    const store = useBoardNews();
    await until(() => expect(store.cards.map((c) => c.card.id)).toEqual(["AB-1"]));
    handlers.board_inbox = () => {
      throw { code: "network", message: "", detail: null };
    };
    await store.refresh();
    expect(store.errorOf("ba-jira")?.code).toBe("network");
    expect(store.cards).toHaveLength(1);
    useVault().status = { state: "locked", keychainAvailable: false, keychainEnabled: false };
    await nextTick();
    expect([store.cards.length, store.news.length]).toEqual([0, 0]);
  });
});

describe("the page and the card by itself", () => {
  const show = <T extends VueWrapper>(w: T) => (open.push(() => w.unmount()), w);
  it("lists my cards from every account and the news", async () => {
    const page = show(mount(BoardsView, { global, attachTo: document.body, props: { leafId: "l", visible: true } }));
    const store = useBoardNews();
    store.view = "mine";
    await until(() => expect(page.text()).toContain("Move the order history to the new API"));
    await until(() => expect(page.text()).toContain("Call the electricity company"));
    store.view = "news";
    await store.refresh();
    await until(() => expect(page.text()).toContain("Bea Lindqvist mentioned you"));
    await page.findAll("button").find((b) => b.text() === "Mark all as read")!.trigger("click");
    expect(store.unread).toBe(0);
  });
  it("reads and changes only that card", async () => {
    const pane = show(mount(CardPane, { global, attachTo: document.body, props: { leafId: "l", pane: { kind: "card", accountId: "ba-jira", boardId: "7", cardId: "SHOP-41", title: "" }, visible: true, active: true } }));
    await until(() => expect(pane.text()).toContain("Bea Lindqvist"));
    expect(sent("board_cards")).toEqual([]);
    await pane.get('[aria-label="Flag as impediment"]').trigger("click");
    await until(() => expect(sent("board_card_edit")).toMatchObject([{ boardId: "7", cardId: "SHOP-41", change: { type: "flag", on: true } }]));
  });
});

describe("the search of cards", () => {
  it("asks every account after a pause, and one that fails does not hide the others", async () => {
    handlers.board_find = ({ accountId }) => {
      if (accountId === "ba-azure") throw { code: "network", message: "", detail: null };
      return accountId === "ba-jira" ? [card("AB-1")] : [];
    };
    const text = ref("ab");
    const scope = effectScope();
    open.push(() => scope.stop());
    const { found, searching, failed } = scope.run(() => useCardSearch(() => text.value, () => true))!;
    expect(searching.value).toBe(false);
    text.value = "ab-";
    text.value = "ab-1";
    await until(() => expect(searching.value).toBe(false));
    expect(found.value.map((c) => [c.accountId, c.card.id])).toEqual([["ba-jira", "AB-1"]]);
    expect(failed.value).toHaveLength(1);
    expect(sent("board_find").every((a) => a.text === "ab-1")).toBe(true);
    text.value = "";
    expect(found.value).toEqual([]);
  });
});

describe("around the page", () => {
  const show = <T extends VueWrapper>(w: T) => (open.push(() => w.unmount()), w);
  it("finds a card by its key in the palette and opens its tab", async () => {
    show(mount(CommandPalette, { global, attachTo: document.body }));
    const input = await until(() => {
      const found = document.querySelector<HTMLInputElement>("[role=combobox]");
      expect(found).toBeTruthy();
      return found!;
    });
    input.value = "shop-41";
    input.dispatchEvent(new Event("input"));
    const option = await until(() => {
      const found = [...document.querySelectorAll<HTMLElement>("[role=option]")].find((o) => o.textContent.includes("SHOP-41"));
      expect(found).toBeTruthy();
      return found!;
    });
    expect(document.body.textContent).toContain("In the boards");
    option.click();
    await until(() => expect(leaves(useTabs().active.root)[0].pane).toMatchObject({ kind: "card", cardId: "SHOP-41" }));
  });
  it("shows in the rail how many news wait", async () => {
    const rail = show(mount(NavRail, { global }));
    const store = useBoardNews();
    await until(() => expect(store.waiting).toBe(false));
    await store.refresh();
    await until(() => expect(store.unread).toBeGreaterThan(0));
    await nextTick();
    expect(rail.find(`[aria-label="Boards: ${store.unread} news"]`).exists()).toBe(true);
    store.markRead();
    await nextTick();
    expect(rail.find('[aria-label="Boards"]').exists()).toBe(true);
  });
  it("turns off a kind of notice and an account, and names the branch", async () => {
    show(mount(SettingsDialog, { global, attachTo: document.body }));
    await nextTick();
    const control = (name: string) => [...document.querySelectorAll<HTMLElement>("[role=dialog] label")].find((l) => l.textContent.trim() === name)!.parentElement!.parentElement!.querySelector<HTMLElement>("button")!;
    control("Mentions").click();
    await until(() => expect(usePrefs().value.boardNoticesOff).toEqual(["mentioned"]));
    control("Shop").click();
    await until(() => expect(sent("entity_save")).toMatchObject([{ value: { id: "ba-jira", quiet: true } }]));
    const name = document.querySelector<HTMLInputElement>("[role=dialog] input.field")!;
    name.value = "{type}/{key}";
    name.dispatchEvent(new Event("change"));
    await until(() => expect(usePrefs().value.boardBranch).toBe("{type}/{key}"));
    await nextTick();
    expect(document.body.textContent).toContain("task/ABC-123");
  });
});

describe("the branch of a card", () => {
  const about = (key: string, title: string, type = "Bug") => ({ key, title, cardType: { id: "1", name: type } });
  it("has a name git accepts, whatever the title says", () => {
    const name = "feature/{key}-{title}";
    expect(branchName(name, about("ABC-123", "Página lenta: /etc & \"$(rm -rf)\""))).toBe("feature/ABC-123-pagina-lenta-etc-rm-rf");
    expect(branchName(name, about("#12", "🚀"))).toBe("feature/12");
    expect(branchName(name, about("", "--force ..lock"))).toBe("feature/force-lock");
    expect(branchName("{type}/{title}", about("A-1", "x", "User Story"))).toBe("user-story/x");
    expect(slug("one two three", 8)).toBe("one-two");
    expect(slug("a".repeat(90))).toHaveLength(50);
  });
  it("belongs to a project of the tool", () => {
    expect([projectOf("jira", "7", { key: "ABC-1" }), projectOf("azureDevops", "p1/t1/b1", { key: "#1" }), projectOf("trello", "b9", { key: "#1" })]).toEqual(["ABC", "p1", "b9"]);
  });
  it("starts in the folder of the project, and stops when there are changes", async () => {
    const answers = [{ type: "dirty", files: 2 }, { type: "created" }];
    Object.assign(handlers, { "plugin:dialog|open": () => "C:/code/shop", board_branch: () => answers.shift() });
    const w = mount(BranchDialog, { global, attachTo: document.body, props: { accountId: "ba-jira", boardId: "7", card: card("SHOP-41", { title: "Coupon twice" }).card } });
    open.push(() => w.unmount());
    await nextTick();
    const button = (text: string) => [...document.querySelectorAll<HTMLButtonElement>("[role=dialog] button")].find((b) => b.textContent.trim() === text)!;
    expect(button("Create branch and open terminal").disabled).toBe(true);
    button("Choose folder").click();
    await until(() => expect(button("Create branch and open terminal").disabled).toBe(false));
    button("Create branch and open terminal").click();
    await until(() => expect(document.body.textContent).toContain("2 files with changes"));
    expect(w.emitted("close")).toBeUndefined();
    expect(sent("board_branch")).toEqual([{ folder: "C:/code/shop", name: "feature/SHOP-41-coupon-twice" }]);
    button("Create branch and open terminal").click();
    await until(() => expect(w.emitted("close")).toBeTruthy());
    expect(leaves(useTabs().active.root)[0].pane).toMatchObject({ kind: "terminal", source: { type: "local", cwd: "C:/code/shop" } });
    expect(folderOf("ba-jira", "SHOP")).toBe("C:/code/shop");
  });
});
