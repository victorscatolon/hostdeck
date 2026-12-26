/** Boards for the simulator: one of Jira, with a workflow, one of Trello, and one of Azure DevOps, with lanes. What is changed stays until the page reloads. */
import type { Board } from "@/ipc/bindings/Board";
import type { BoardAccount } from "@/ipc/bindings/BoardAccount";
import type { BoardCapabilities } from "@/ipc/bindings/BoardCapabilities";
import type { BoardLink } from "@/ipc/bindings/BoardLink";
import type { BoardTool } from "@/ipc/bindings/BoardTool";
import type { BoardInbox } from "@/ipc/bindings/BoardInbox";
import type { BoardUser } from "@/ipc/bindings/BoardUser";
import type { CardAttachment } from "@/ipc/bindings/CardAttachment";
import type { CardChange } from "@/ipc/bindings/CardChange";
import type { BranchStart } from "@/ipc/bindings/BranchStart";
import type { CardNews } from "@/ipc/bindings/CardNews";
import type { FoundCard } from "@/ipc/bindings/FoundCard";
import type { InboxMark } from "@/ipc/bindings/InboxMark";
import type { CardChild } from "@/ipc/bindings/CardChild";
import type { CardComment } from "@/ipc/bindings/CardComment";
import type { CardHistory } from "@/ipc/bindings/CardHistory";
import type { CardLabel } from "@/ipc/bindings/CardLabel";
import type { CardScope } from "@/ipc/bindings/CardScope";
import type { CardStatus } from "@/ipc/bindings/CardStatus";
import type { CardSummary } from "@/ipc/bindings/CardSummary";
import type { CardTarget } from "@/ipc/bindings/CardTarget";
import type { CardTransition } from "@/ipc/bindings/CardTransition";
import type { Checklist } from "@/ipc/bindings/Checklist";
import type { ChecklistChange } from "@/ipc/bindings/ChecklistChange";
import type { ErrorCode } from "@/ipc/bindings/ErrorCode";
import type { MoveRequest } from "@/ipc/bindings/MoveRequest";
import type { MoveResult } from "@/ipc/bindings/MoveResult";
import type { NewCard } from "@/ipc/bindings/NewCard";

interface Context {
  fail: (code: ErrorCode, message?: string, detail?: string | null) => never;
}
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
const DAY = 86_400_000;

export const boardEntities = (): { boardAccount: BoardAccount[]; boardLink: BoardLink[] } => ({
  boardAccount: [
    { id: "ba-jira", name: "Shop", tool: "jira", url: "https://shop.example.com", username: "alex@example.com", secretId: "s-ba-jira", apiKey: "", expiresAt: new Date(Date.now() + 9 * DAY).toISOString().slice(0, 10), color: null, quiet: false, sort: 1 },
    { id: "ba-azure", name: "Warehouse", tool: "azureDevops", url: "https://dev.azure.example.com/warehouse", username: "", secretId: "s-ba-azure", apiKey: "", expiresAt: null, color: null, quiet: false, sort: 3 },
    { id: "ba-trello", name: "Personal", tool: "trello", url: "", username: "", secretId: "s-ba-trello", apiKey: "", expiresAt: null, color: null, quiet: false, sort: 2 },
  ],
  boardLink: [
    { id: "bl-shop", accountId: "ba-jira", boardId: "7", name: "Shop team", color: null, favorite: true, sort: 1, lastSprintId: null, lastProjectId: null, lastTypeId: null },
    { id: "bl-stock", accountId: "ba-azure", boardId: "az", name: "Stock – Stories", color: null, favorite: false, sort: 3, lastSprintId: null, lastProjectId: null, lastTypeId: null },
    { id: "bl-home", accountId: "ba-trello", boardId: "t1", name: "House move", color: null, favorite: false, sort: 2, lastSprintId: null, lastProjectId: null, lastTypeId: null },
  ],
});

const LABELLED: BoardCapabilities = { flag: "label", sprints: false, lanes: false, cardTypes: false, priorities: false, manyAssignees: true, checklists: true, subtasks: false, appKey: "simulator-key" };
const CAPABILITIES: Record<BoardTool, BoardCapabilities> = {
  jira: { flag: "native", sprints: true, lanes: false, cardTypes: true, priorities: true, manyAssignees: false, checklists: false, subtasks: true, appKey: null },
  azureDevops: { ...LABELLED, sprints: true, lanes: true, cardTypes: true, priorities: true, manyAssignees: false, checklists: false, subtasks: true, appKey: null },
  trello: LABELLED,
};
const person = (id: string, name: string): BoardUser => ({ id, name, avatarUrl: null, mention: `[@${name}](mention:${id})` });
const ALEX = person("u1", "Alex Moreau");
const PEOPLE = [ALEX, person("u2", "Bea Lindqvist"), person("u3", "Chidi Okafor"), person("u4", "Dana Reyes")];
const LABELS: CardLabel[] = [["checkout", "blue"], ["performance", "orange"], ["mobile", "green"], ["Blocked", "red"]].map(([name, color]) => ({ id: name, name, color }));
const status = (id: string, name: string, category: CardStatus["category"]): CardStatus => ({ id, name, category });

const TODO = status("1", "To do", "toDo");
const DOING = status("2", "In progress", "doing");
const REVIEW = status("3", "Review", "doing");
const TEST = status("4", "Test", "doing");
const DONE = status("5", "Done", "done");
/** Only one step at a time, and concluding asks for a resolution. */
const NEXT: Record<string, CardStatus[]> = { "1": [DOING], "2": [TODO, REVIEW], "3": [DOING, TEST], "4": [REVIEW, DONE], "5": [TODO] };
const step = (from: string, to: CardStatus): CardTransition => ({
  id: `${from}-${to.id}`, name: to.name, to,
  fields: to === DONE ? [{ id: "resolution", name: "Resolution", kind: "option", required: true, options: [{ id: "r1", name: "Fixed" }, { id: "r2", name: "Will not do" }] }] : [],
});

const JIRA: Board = {
  info: { id: "7", name: "Shop team", place: "Shop", url: "https://shop.example.com/boards/7" },
  columns: [
    { id: "0", name: "To do", statuses: [TODO], min: null, max: null },
    { id: "1", name: "Doing", statuses: [DOING, REVIEW], min: null, max: 3 },
    { id: "2", name: "Test", statuses: [TEST], min: null, max: null },
    { id: "3", name: "Done", statuses: [DONE], min: null, max: null },
  ],
  lanes: [], canRank: true, activeOnly: true,
  sprints: [
    { id: "s10", name: "Sprint 10", state: "active", startMs: Date.now() - 5 * DAY, endMs: Date.now() + 9 * DAY },
    { id: "s11", name: "Sprint 11", state: "future", startMs: null, endMs: null },
  ],
};
const lists = ["To pack", "Packing", "Done"].map((name, i) => status(`l${i}`, name, i === 2 ? "done" : "doing"));
const TRELLO: Board = { info: { id: "t1", name: "House move", place: "Personal", url: "https://trello.example.com/b/t1" }, columns: lists.map((s) => ({ id: s.id, name: s.name, statuses: [s], min: null, max: null })), lanes: [], sprints: [], canRank: true, activeOnly: false };
const states = [["New", "toDo"], ["Work", "doing"], ["Check", "doing"], ["Closed", "done"]].map(([name, category]) => status(name, name, category as CardStatus["category"]));
/** The cards have the state of their type, and not the one of the column. */
const AZURE: Board = {
  info: { id: "az", name: "Stock – Stories", place: "Warehouse", url: "https://dev.azure.example.com/warehouse" },
  columns: states.map((s, i) => ({ id: s.id, name: s.name, statuses: [s], min: null, max: i === 1 ? 2 : null })),
  lanes: [{ id: "ln0", name: "" }, { id: "ln1", name: "Expedite" }], sprints: JIRA.sprints, canRank: true, activeOnly: false,
};
const BOARDS: Record<string, Board> = { "7": JIRA, t1: TRELLO, az: AZURE };

const day = (n: number) => new Date(Date.now() + n * DAY).toISOString().slice(0, 10);
const card = (key: string, title: string, at: CardStatus, patch: Partial<CardSummary> = {}): CardSummary => ({
  id: key, key, title, url: `https://shop.example.com/browse/${key}`, cardType: { id: "3", name: "Task" }, columnId: columnOf(JIRA, at.id), laneId: null, status: at, assignees: [], labels: [],
  priority: { id: "2", name: "Medium" }, due: null, flagged: false, sprintId: "s10", parent: null, updatedMs: Date.now() - DAY, ...patch,
});
const columnOf = (board: Board, statusId: string) => board.columns.find((c) => c.statuses.some((s) => s.id === statusId))?.id ?? null;
const pack = (id: string, title: string, at: CardStatus, patch: Partial<CardSummary> = {}) => card(id, title, at, { key: "", columnId: at.id, cardType: null, priority: null, sprintId: null, url: "https://trello.example.com/c/1", ...patch });

const item = (n: number, title: string, column: number, patch: Partial<CardSummary> = {}) => card(`${n}`, title, status("Active", "Active", states[column].category), { key: `#${n}`, columnId: states[column].id, laneId: "ln0", cardType: { id: "User Story", name: "User Story" }, url: "https://dev.azure.example.com/warehouse/1", ...patch });

export function boardsMock({ fail }: Context): Record<string, (args: never) => unknown> {
  const cards: Record<string, CardSummary[]> = {
    "7": [
      card("SHOP-41", "Coupon is applied twice when the page is reloaded during checkout", TODO, { cardType: { id: "1", name: "Bug" }, priority: { id: "1", name: "High" }, labels: [LABELS[0]], assignees: [ALEX], due: day(-1) }),
      card("SHOP-44", "Show the delivery estimate on the product page", TODO, { cardType: { id: "2", name: "Story" }, labels: [LABELS[2]] }),
      card("SHOP-47", "Update the terms of the return policy", TODO),
      card("SHOP-38", "Product images load slowly on mobile", DOING, { assignees: [PEOPLE[1]], labels: [LABELS[1], LABELS[2]], flagged: true }),
      card("SHOP-39", "Move the order history to the new API", REVIEW, { assignees: [ALEX], due: day(3) }),
      card("SHOP-35", "Send the invoice again from the order page", TEST, { assignees: [PEOPLE[2]] }),
      card("SHOP-30", "Fix the total in the order e-mail", DONE, { assignees: [PEOPLE[3]], cardType: { id: "1", name: "Bug" } }),
      card("SHOP-52", "Try a shorter sign-up form", TODO, { sprintId: "s11" }),
      card("SHOP-60", "Study gift cards", TODO, { sprintId: null }),
    ],
    az: [item(201, "Read the bar code with the camera", 0), item(202, "Warn when an item is about to run out", 1, { assignees: [ALEX], parent: { id: "90", name: "Fewer empty shelves" } }), item(203, "The count is wrong after a return", 1, { laneId: "ln1", cardType: { id: "Bug", name: "Bug" }, flagged: true, labels: [LABELS[3]] }), item(204, "Print the labels in two sizes", 2, { sprintId: null })],
    t1: [pack("t-1", "Books from the office", lists[0], { labels: [{ id: "x", name: "fragile", color: "red" }] }), pack("t-2", "Call the electricity company", lists[1], { assignees: [ALEX, PEOPLE[1]] })],
  };
  const comments = new Map<string, CardComment[]>([
    ["SHOP-41", [{ id: "c1", author: PEOPLE[1], text: { markdown: "It happens with **every** coupon. Steps:\n\n1. Apply the coupon\n2. Reload the page", editable: true }, createdMs: Date.now() - 2 * DAY, edited: false, mine: false }]],
  ]);
  const descriptions = new Map([["SHOP-41", "The discount is applied again each time the page is reloaded.\n\n- [ ] Cover it with a test\n- [ ] Check the orders of last week"]]);
  const checklists = new Map<string, Checklist[]>([["t-1", [{ id: "k1", name: "Before the truck", items: [{ id: "i1", name: "Buy boxes", done: true }, { id: "i2", name: "Label them by room", done: false }] }]]]);
  const children = new Map<string, CardChild[]>([["SHOP-41", [{ id: "SHOP-39", key: "SHOP-39", title: "Move the order history to the new API", status: REVIEW, url: null }]]]);
  const attachments = new Map<string, CardAttachment[]>([["SHOP-41", [{ id: "f1", name: "receipt.png", mime: "image/png", size: 68, createdMs: Date.now() - 2 * DAY, link: null }, { id: "f2", name: "steps.pdf", mime: "application/pdf", size: 48_300, createdMs: Date.now() - 2 * DAY, link: null }]]]);
  let next = 61;

  const find = (boardId: string, id: string) => cards[boardId].find((c) => c.id === id) ?? fail("notFound", "card");
  const put = (boardId: string, id: string, patch: Partial<CardSummary>) => {
    const now = { ...find(boardId, id), ...patch, updatedMs: Date.now() };
    cards[boardId] = cards[boardId].map((c) => (c.id === id ? now : c));
    return now;
  };
  function rank(boardId: string, id: string, { beforeId, afterId }: CardTarget) {
    if (!beforeId && !afterId) return;
    const moved = find(boardId, id);
    const rest = cards[boardId].filter((c) => c.id !== id);
    const at = beforeId ? rest.findIndex((c) => c.id === beforeId) : rest.findIndex((c) => c.id === afterId) + 1;
    cards[boardId] = [...rest.slice(0, at), moved, ...rest.slice(at)];
  }
  /** Shortest way in the workflow. */
  function way(from: string, targets: string[]): CardTransition[] {
    const seen = new Set([from]);
    let paths: CardTransition[][] = NEXT[from].map((s) => [step(from, s)]);
    while (paths.length) {
      const found = paths.find((p) => targets.includes(p.at(-1)!.to.id));
      if (found) return found;
      paths = paths.flatMap((p) => {
        const at = p.at(-1)!.to;
        if (seen.has(at.id)) return [];
        seen.add(at.id);
        return NEXT[at.id].filter((s) => !seen.has(s.id)).map((s) => [...p, step(at.id, s)]);
      });
    }
    return [];
  }
  async function move(boardId: string, request: MoveRequest): Promise<MoveResult> {
    const board = BOARDS[boardId];
    const column = board.columns.find((c) => c.id === request.target.columnId) ?? fail("notFound", "column");
    const targets = request.target.statusId ? [request.target.statusId] : column.statuses.map((s) => s.id);
    const steps: CardTransition[] = [];
    let now = find(boardId, request.cardId);
    if (boardId !== "7") {
      now = put(boardId, now.id, { status: boardId === "az" ? { ...now.status, category: column.statuses[0].category } : column.statuses[0], columnId: column.id, laneId: request.target.laneId ?? now.laneId });
      rank(boardId, now.id, request.target);
      return { card: now, steps, stop: null };
    }
    while (!targets.includes(now.status.id)) {
      const [one] = way(now.status.id, targets);
      if (one.fields.some((f) => !(f.id in request.fields))) return { card: now, steps, stop: { type: "fields", transition: one } };
      await wait(150);
      now = put(boardId, now.id, { status: one.to, columnId: columnOf(board, one.to.id) });
      steps.push(one);
    }
    rank(boardId, now.id, request.target);
    return { card: now, steps, stop: null };
  }
  const changed = <T extends { id: string }>(now: T[], { add, remove }: { add: string[]; remove: string[] }, all: T[]): T[] => [...now.filter((x) => !remove.includes(x.id)), ...add.flatMap((id) => all.find((x) => x.id === id) ?? [])];
  const byText = <T extends { name: string }>(items: T[], text: string) => items.filter((i) => i.name.toLowerCase().includes(text.toLowerCase()));

  const boardOf = (accountId: string) => ({ "ba-jira": "7", "ba-azure": "az", "ba-trello": "t1" })[accountId] ?? "7";
  const foundAt = (boardId: string, c: CardSummary): FoundCard => ({ card: c, boardId: boardId === "t1" ? boardId : null, place: BOARDS[boardId].info.place });

  return {
    board_capabilities: () => CAPABILITIES,
    board_test: async () => (await wait(300), ALEX),
    board_list: async ({ accountId }: { accountId: string }) => {
      await wait(300);
      if (accountId === "ba-azure") return [AZURE.info];
      return accountId === "ba-trello" ? [TRELLO.info, { ...TRELLO.info, id: "t2", name: "Trips" }] : [JIRA.info, { ...JIRA.info, id: "8", name: "Support", place: "Service" }];
    },
    board_open: async ({ boardId }: { boardId: string }) => (await wait(250), BOARDS[boardId] ?? fail("notFound", "board")),
    board_cards: async ({ boardId, scope }: { boardId: string; scope: CardScope }) => {
      await wait(200);
      const of = (id: string | null) => cards[boardId].filter((c) => c.sprintId === id);
      const found = scope.type === "board" && !BOARDS[boardId].activeOnly ? cards[boardId] : of(scope.type === "sprint" ? scope.sprintId : scope.type === "backlog" ? null : "s10");
      return { cards: found, truncated: false };
    },
    board_card: async ({ boardId, cardId }: { boardId: string; cardId: string }) => {
      await wait(200);
      return { summary: find(boardId, cardId), description: { markdown: descriptions.get(cardId) ?? "", editable: cardId !== "SHOP-39" }, reporter: PEOPLE[3], createdMs: Date.now() - 12 * DAY, comments: comments.get(cardId) ?? [], moreComments: false, checklists: checklists.get(cardId) ?? [], children: children.get(cardId) ?? [], attachments: attachments.get(cardId) ?? [] };
    },
    board_move_plan: ({ boardId, request }: { boardId: string; request: MoveRequest }) => {
      const column = BOARDS[boardId].columns.find((c) => c.id === request.target.columnId)!;
      return { steps: way(find(boardId, request.cardId).status.id, column.statuses.map((s) => s.id)), complete: true, throughDone: false, options: [] };
    },
    board_move: async ({ boardId, request }: { boardId: string; request: MoveRequest }) => {
      await wait(300);
      if (request.cardId === "SHOP-47") fail("permissionDenied", "You do not have permission to transition this issue.");
      return move(boardId, request);
    },
    board_card_edit: async ({ boardId, cardId, change }: { boardId: string; cardId: string; change: CardChange }) => {
      await wait(300);
      switch (change.type) {
        case "title": return put(boardId, cardId, { title: change.value });
        case "description": return (descriptions.set(cardId, change.markdown), put(boardId, cardId, {}));
        case "assignees": return put(boardId, cardId, { assignees: BOARDS[boardId] === TRELLO ? changed(find(boardId, cardId).assignees, change, PEOPLE) : PEOPLE.filter((p) => change.add.includes(p.id)) });
        case "labels": return put(boardId, cardId, { labels: changed(find(boardId, cardId).labels, change, [...LABELS, ...change.add.map((id) => ({ id, name: id, color: null }))]) });
        case "priority": return put(boardId, cardId, { priority: PRIORITIES.find((p) => p.id === change.id) ?? null });
        case "due": return put(boardId, cardId, { due: change.date });
        case "flag": return put(boardId, cardId, { flagged: change.on });
        case "sprint": return put(boardId, cardId, { sprintId: change.id });
      }
    },
    board_comment: async ({ cardId, markdown }: { cardId: string; markdown: string }) => {
      await wait(300);
      const sent: CardComment = { id: `c${Date.now()}`, author: ALEX, text: { markdown, editable: true }, createdMs: Date.now(), edited: false, mine: true };
      comments.set(cardId, [...(comments.get(cardId) ?? []), sent]);
      return sent;
    },
    board_checklist: async ({ cardId, change }: { cardId: string; change: ChecklistChange }) => {
      await wait(200);
      const now = structuredClone(checklists.get(cardId) ?? []);
      if (change.type === "create") now.push({ id: `k${next++}`, name: change.name, items: [] });
      else if (change.type === "add") now.find((l) => l.id === change.checklistId)?.items.push({ id: `i${next++}`, name: change.name, done: false });
      else if (change.type === "check") now.flatMap((l) => l.items).filter((i) => i.id === change.itemId).forEach((i) => (i.done = change.done));
      else now.forEach((l) => (l.items = l.items.filter((i) => i.id !== change.itemId)));
      checklists.set(cardId, now);
      return now;
    },
    board_child_add: async ({ boardId, cardId, title }: { boardId: string; cardId: string; title: string }) => {
      await wait(300);
      const id = boardId === "az" ? `${next++ + 200}` : `SHOP-${next++}`;
      const child: CardChild = { id, key: boardId === "az" ? `#${id}` : id, title, status: boardId === "az" ? status("New", "New", "toDo") : TODO, url: null };
      children.set(cardId, [...(children.get(cardId) ?? []), child]);
      return child;
    },
    board_history: async (): Promise<CardHistory> => {
      await wait(250);
      const change = (kind: CardHistory["events"][number]["changes"][number]["kind"], from: string, to: string, name = "") => ({ kind, name, from, to });
      return {
        events: [
          { id: "h3", author: PEOPLE[1], atMs: Date.now() - DAY, changes: [change("status", "To do", "In progress"), change("assignee", "", "Alex Moreau")] },
          { id: "h2", author: ALEX, atMs: Date.now() - 2 * DAY, changes: [change("other", "2", "3", "Story points")] },
          { id: "h1", author: PEOPLE[3], atMs: Date.now() - 12 * DAY, changes: [change("created", "", "To do")] },
        ],
        more: false,
      };
    },
    board_attach: async ({ cardId, path }: { cardId: string; path: string }) => {
      await wait(500);
      const sent: CardAttachment = { id: `f${next++}`, name: path.split(/[\\/]/).at(-1)!, mime: "", size: 1200, createdMs: Date.now(), link: null };
      attachments.set(cardId, [...(attachments.get(cardId) ?? []), sent]);
      return sent;
    },
    board_attachment_read: async () => {
      await wait(300);
      return Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=="), (c) => c.charCodeAt(0)).buffer;
    },
    board_attachment_save: () => wait(200),
    board_inbox: async ({ accountId, mark }: { accountId: string; mark: InboxMark | null }): Promise<BoardInbox> => {
      await wait(250);
      const boardId = boardOf(accountId);
      const mine = cards[boardId].filter((c) => c.assignees.some((a) => a.id === ALEX.id)).map((c) => foundAt(boardId, c));
      // The second reading of Jira has something to tell, once.
      const news: CardNews[] = accountId === "ba-jira" && mark && mine[0] ? [{ id: "SHOP:n1", kind: "mentioned", card: mine[0], author: PEOPLE[1], atMs: Date.now(), status: "" }] : [];
      return { cards: mine, truncated: false, news, mark: { cards: {}, atMs: Date.now() } };
    },
    board_find: async ({ accountId, text }: { accountId: string; text: string }) => {
      await wait(250);
      const boardId = boardOf(accountId);
      const wanted = text.toLowerCase();
      return cards[boardId].filter((c) => `${c.key} ${c.title}`.toLowerCase().includes(wanted)).map((c) => foundAt(boardId, c));
    },
    board_locate: async ({ accountId }: { accountId: string }) => (await wait(150), boardOf(accountId)),
    board_branch: async (): Promise<BranchStart> => (await wait(300), { type: "created" }),
    board_card_types: async ({ boardId }: { boardId: string }) => {
      await wait(200);
      const project = { id: boardId, name: BOARDS[boardId].info.place };
      if (boardId === "az") return ["User Story", "Bug"].map((name) => ({ project, cardType: { id: name, name } }));
      return boardId === "t1" ? [{ project, cardType: { id: "card", name: "Card" } }] : [["3", "Task"], ["1", "Bug"], ["2", "Story"]].map(([id, name]) => ({ project, cardType: { id, name } }));
    },
    board_new_card_fields: async ({ typeId }: { typeId: string }) => {
      await wait(150);
      return typeId === "1" ? [{ id: "env", name: "Where it happens", kind: "option", required: true, options: [{ id: "e1", name: "Production" }, { id: "e2", name: "Staging" }] }] : [];
    },
    board_card_create: async ({ boardId, card: made }: { boardId: string; card: NewCard }) => {
      await wait(400);
      const id = { t1: `t-${next}`, az: `${next + 200}` }[boardId] ?? `SHOP-${next}`;
      next++;
      const type = { "1": "Bug", "2": "Story", "3": "Task" }[made.typeId];
      const people = PEOPLE.filter((p) => made.assigneeIds.includes(p.id));
      const start = boardId === "az" ? item(Number(id), made.title, 0, { cardType: { id: made.typeId, name: made.typeId }, assignees: people, due: made.due, sprintId: made.sprintId }) : boardId === "t1" ? pack(id, made.title, lists[0], { assignees: people, due: made.due }) : card(id, made.title, TODO, { cardType: { id: made.typeId, name: type ?? "Task" }, assignees: people, due: made.due, sprintId: made.sprintId, labels: LABELS.filter((l) => made.labelIds.includes(l.id)) });
      cards[boardId].push(start);
      descriptions.set(id, made.description);
      const moved = await move(boardId, { cardId: id, target: made.target, fields: made.fields, allowDone: false, nextId: null });
      return { card: moved.card ?? start, sprintError: null, stop: moved.stop };
    },
    board_people: async ({ text }: { text: string }) => (await wait(150), byText(PEOPLE, text)),
    board_labels: async ({ text }: { text: string }) => (await wait(150), byText(LABELS, text)),
    board_priorities: () => PRIORITIES,
  };
}
const PRIORITIES = [["1", "High"], ["2", "Medium"], ["3", "Low"]].map(([id, name]) => ({ id, name }));
