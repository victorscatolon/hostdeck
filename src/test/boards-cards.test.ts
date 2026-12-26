import { isImage, mentionAt, readable, safeName } from "@/lib/boards/text";
import { describe, expect, it } from "vitest";
import type { BoardColumn } from "@/ipc/bindings/BoardColumn";
import type { CardSummary } from "@/ipc/bindings/CardSummary";
import type { Sprint } from "@/ipc/bindings/Sprint";
import { tidyUrl, tokenPage } from "@/lib/boards/accounts";
import { byColumn, byLane, difference, initials, isLate, labelColor, matches, ME, mergeCards, neighbours, noFilter, NOBODY, placeCard, putBack, sprintForNew } from "@/lib/boards/cards";
import { isFilled } from "@/lib/boards/fields";
import { targetOf } from "@/lib/boards/use-board";
import { parseLayout } from "@/lib/workspace";

const status = (id: string) => ({ id, name: id, category: "doing" as const });
const card = (id: string, columnId: string | null = "a", patch: Partial<CardSummary> = {}): CardSummary => ({
  id, key: id, title: id, url: null, cardType: null, columnId, laneId: null, status: status("s1"), assignees: [], labels: [], priority: null, due: null, flagged: false, sprintId: null, parent: null, updatedMs: 1, ...patch,
});
const column = (id: string, ...statuses: string[]): BoardColumn => ({ id, name: id, statuses: statuses.map(status), min: null, max: null });
const COLUMNS = [column("a", "s1"), column("b", "s2", "s3")];
const ids = (cards: CardSummary[]) => cards.map((c) => c.id).join("");

describe("cards of a board", () => {
  it("go to their columns, and the lost ones are not hidden", () => {
    const map = byColumn([card("1"), card("2", "b"), card("3", null), card("4", "gone"), card("5")], COLUMNS);
    expect([...map].map(([id, list]) => [id, ids(list)])).toEqual([["a", "15"], ["b", "2"], ["", "34"]]);
  });
  it("are filtered by text without accents, by person, label and flag", () => {
    const ana = { id: "u1", name: "Ana", avatarUrl: null, mention: "" };
    const it1 = card("AB-1", "a", { title: "Página lenta", assignees: [ana], labels: [{ id: "web", name: "web", color: null }], cardType: { id: "bug", name: "Bug" }, flagged: true });
    const yes = (patch: object, me: string | null = "u1") => matches(it1, { ...noFilter(), ...patch }, me);
    expect([yes({ text: "pagina ab-1" }), yes({ who: ME }), yes({ who: "u1", label: "web", type: "bug", flagged: true })]).toEqual([true, true, true]);
    expect([yes({ text: "rapida" }), yes({ who: ME }, "u2"), yes({ who: ME }, null), yes({ who: NOBODY }), yes({ label: "api" }), yes({ type: "task" })]).toEqual([false, false, false, false, false, false]);
  });
  it("take their new place at once and can go back", () => {
    const cards = [card("1"), card("2"), card("3", "b"), card("4", "b")];
    const moved = placeCard(cards, "1", targetOf("b", { beforeId: "4" }), COLUMNS);
    expect(ids(moved)).toBe("2314");
    expect(moved[2]).toMatchObject({ columnId: "b", status: { id: "s2" } });
    expect(ids(placeCard(cards, "1", targetOf("b", { afterId: "4" }), COLUMNS))).toBe("2341");
    // Without neighbours, the order does not change.
    expect(ids(placeCard(cards, "2", targetOf("b", { statusId: "s3" }), COLUMNS))).toBe("1234");
    expect(ids(putBack(moved, cards[0], null))).toBe("1234");
    expect(ids(putBack(placeCard(cards, "2", targetOf("a", { beforeId: "1" }), COLUMNS), cards[1], "1"))).toBe("1234");
  });
  it("each lane has its own, and the first one those without any", () => {
    const lanes = [{ id: "l0", name: "" }, { id: "l1", name: "Urgent" }];
    const all = [card("1", "a", { laneId: "l1" }), card("2"), card("3", "a", { laneId: "gone" })];
    expect(byLane(all, lanes).map((l) => ids(l.cards))).toEqual(["23", "1"]);
    expect(byLane(all, [])).toEqual([{ id: null, name: "", cards: all }]);
  });
  it("a list is changed by its difference", () => {
    const [a, b, c] = ["a", "b", "c"].map((id) => ({ id }));
    expect(difference([a, b], [b, c])).toEqual({ add: ["c"], remove: ["a"] });
  });
  it("tell the tool a single neighbour", () => {
    expect(neighbours([card("1"), card("2")], "2")).toEqual({ beforeId: "2", afterId: null });
    expect(neighbours([card("1"), card("2")], null)).toEqual({ beforeId: null, afterId: "2" });
    expect(neighbours([], null)).toEqual({ beforeId: null, afterId: null });
  });
  it("keep what was just changed here over an older list", () => {
    const local = [card("1", "b", { updatedMs: 5 }), card("2", "b", { updatedMs: 5 }), card("3"), card("new", "a")];
    const found = [card("1", "a"), card("2", "a", { updatedMs: 9 }), card("4")];
    const merged = mergeCards(found, local, new Set(["1", "2", "new"]), new Set());
    expect(merged.map((c) => [c.id, c.columnId])).toEqual([["1", "b"], ["2", "a"], ["4", "a"], ["new", "a"]]);
    // Being written: whatever comes waits for the answer.
    expect(mergeCards(found, local, new Set(), new Set(["2"]))[1].columnId).toBe("b");
  });
});

describe("a new card", () => {
  const sprints: Sprint[] = [{ id: "1", name: "1", state: "active", startMs: null, endMs: null }, { id: "2", name: "2", state: "future", startMs: null, endMs: null }];
  it("goes to the sprint on the screen, then the last one chosen, then the active one", () => {
    expect(sprintForNew(sprints, "1", { lastSprintId: "2" })).toEqual({ id: "1", lost: false });
    expect(sprintForNew(sprints, null, { lastSprintId: "2" })).toEqual({ id: "2", lost: false });
    expect(sprintForNew(sprints, null, { lastSprintId: null })).toEqual({ id: "1", lost: false });
    expect(sprintForNew(sprints, null, { lastSprintId: "closed" })).toEqual({ id: "1", lost: true });
    expect(sprintForNew([], null, { lastSprintId: "closed" })).toEqual({ id: null, lost: true });
  });
  it("needs every required field", () => {
    const field = (id: string, kind: "text" | "options" | "unsupported", required = true) => ({ id, name: id, kind, required, options: [] });
    expect(isFilled([field("a", "text")], { a: { type: "text", value: " " } })).toBe(false);
    expect(isFilled([field("a", "text"), field("b", "options", false)], { a: { type: "text", value: "x" } })).toBe(true);
    expect(isFilled([field("a", "options")], { a: { type: "options", ids: [] } })).toBe(false);
    expect(isFilled([field("a", "unsupported")], {})).toBe(false);
  });
});

describe("details", () => {
  it("addresses lose the path of the page they were copied from", () => {
    expect(tidyUrl("jira", " shop.atlassian.net/jira/boards/7?a=1 ")).toBe("https://shop.atlassian.net");
    expect(tidyUrl("jira", "https://api.atlassian.com/ex/jira/abc-1/rest")).toBe("https://api.atlassian.com/ex/jira/abc-1");
    expect(tidyUrl("azureDevops", "dev.azure.com/shop/Project/_boards")).toBe("https://dev.azure.com/shop");
    expect(tidyUrl("azureDevops", "https://shop.visualstudio.com/x")).toBe("https://dev.azure.com/shop");
    for (const bad of ["", "shop", "http://shop.atlassian.net", "https://a:b@shop.atlassian.net", "https://api.atlassian.com/"]) expect(tidyUrl("jira", bad), bad).toBeNull();
    expect(tidyUrl("azureDevops", "dev.azure.com")).toBeNull();
    expect(tokenPage("azureDevops", "dev.azure.com/shop")).toBe("https://dev.azure.com/shop/_usersSettings/tokens");
  });
  it("colours, initials and deadlines", () => {
    expect([labelColor("red_dark"), labelColor("#0052cc"), labelColor("#888888"), labelColor("?"), labelColor(null)]).toEqual(["var(--tag-pink)", "var(--tag-blue)", "var(--tag-slate)", null, null]);
    expect([initials("Ana Maria Souza"), initials("élan"), initials("")]).toEqual(["AS", "É", "?"]);
    const today = new Date(2026, 0, 10);
    expect(isLate({ due: "2026-01-09", status: status("x") }, today)).toBe(true);
    expect(isLate({ due: "2026-01-10", status: status("x") }, today)).toBe(false);
    expect(isLate({ due: "2026-01-01", status: { ...status("x"), category: "done" } }, today)).toBe(false);
  });
  it("a board comes back with the workspace", () => {
    const layout = parseLayout({ version: 1, active: 0, tabs: [{ root: { type: "leaf", pane: { kind: "board", linkId: "x", extra: 1 } } }, { root: { type: "leaf", pane: { kind: "board" } } }] });
    expect(layout?.tabs.map((t) => (t.root as { pane: unknown }).pane)).toEqual([{ kind: "board", linkId: "x" }]);
  });
});

describe("the text of a card", () => {
  it("shows who was mentioned and the pictures only the tool can open", () => {
    expect(readable("Hi [@Bea \\[QA\\]](mention:u2), see ![shot](<attachment:9 a.png>) and [docs](https://example.com)")).toBe("Hi **@Bea \\[QA\\]**, see *shot* and [docs](https://example.com)");
  });
  it("finds the mention being typed, and never an e-mail", () => {
    expect(mentionAt("ask @Be", 7)).toEqual({ from: 4, search: "Be" });
    expect(mentionAt("(@João Lu more", 9)).toEqual({ from: 1, search: "João Lu" });
    expect(mentionAt("@", 1)).toEqual({ from: 0, search: "" });
    expect([mentionAt("bea@example", 11), mentionAt("@Bea is not here", 16), mentionAt("ask @Be", 3)]).toEqual([null, null, null]);
  });
  it("suggests only a plain name for a file, whatever the name says", () => {
    expect(["C:\\Users\\x\\Startup\\x.bat", "..\\..\\x", "../../a.txt", "C:x.bat", 'a<b>|"?*.pdf', "report\u202Efdp.exe", "nul.txt", "..", "a/", "", "Relatório final.pdf"].map(safeName)).toEqual(["x.bat", "x", "a.txt", "C_x.bat", "a_b_____.pdf", "report_fdp.exe", "_nul.txt", "file", "file", "file", "Relatório final.pdf"]);
  });
  it("trusts the type of a file before its name, and never shows an SVG", () => {
    expect([["a.png", ""], ["a", "image/jpeg"], ["a.svg", ""], ["a.svg", "image/svg+xml"], ["a.png", "text/html"]].map(([name, mime]) => isImage({ name, mime }))).toEqual([true, true, false, false, false]);
  });
});
