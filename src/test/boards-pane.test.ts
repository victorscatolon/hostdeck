/* eslint-disable @typescript-eslint/only-throw-error -- the format of the errors of the core */
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { mount, type VueWrapper } from "@vue/test-utils";
import { createPinia, setActivePinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { nextTick } from "vue";
import { boardEntities, boardsMock } from "../../dev/mock/boards";
import UiSelect from "@/components/ui/UiSelect.vue";
import MoveDialog from "@/dialogs/boards/MoveDialog.vue";
import NewCardDialog from "@/dialogs/boards/NewCardDialog.vue";
import { i18n } from "@/i18n";
import type { CardSummary } from "@/ipc/bindings/CardSummary";
import type { CreateResult } from "@/ipc/bindings/CreateResult";
import type { MoveRequest } from "@/ipc/bindings/MoveRequest";
import type { NewCard } from "@/ipc/bindings/NewCard";
import { useEntities } from "@/stores/entities";
import { useUi, type DialogMap } from "@/stores/ui";
import { useVault } from "@/stores/vault";
import BoardPane from "@/views/boards/BoardPane.vue";

/** The board against the core of the simulator, which has a workflow. */
type Args = Record<string, unknown>;
let calls: [string, Args][];
let handlers: Record<string, (a: Args) => unknown>;
type Pane = VueWrapper<InstanceType<typeof BoardPane>>;
const open: (() => void)[] = [];
const global = { plugins: [i18n] };
const sent = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);
const until = <T>(check: () => T) => vi.waitFor(check, { timeout: 5000, interval: 20 });

beforeEach(() => {
  setActivePinia(createPinia());
  i18n.global.locale.value = "en";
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
    if (cmd === "entity_save") return a.value;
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
  clearMocks();
});

async function board(linkId = "bl-shop") {
  const pane = mount(BoardPane, { global, attachTo: document.body, props: { leafId: "leaf", pane: { kind: "board", linkId }, visible: true, active: true } });
  open.push(() => pane.unmount());
  await until(() => expect(pane.findAll("[data-column]").length).toBeGreaterThan(0));
  return pane as Pane;
}
const keysOf = (pane: Pane, column: string) => pane.findAll(`[data-column="${column}"] [data-card]`).map((c) => c.attributes("data-card"));
const press = (pane: Pane, id: string, key: string, altKey = false) => pane.get(`[data-card="${id}"]`).trigger("keydown", { key, altKey });
const dialog = <K extends keyof DialogMap>(name: K) => useUi().dialogs.find((d) => d.name === name)?.props as DialogMap[K] | undefined;

describe("the board", () => {
  it("shows the cards of the active sprint in their columns", async () => {
    const pane = await board();
    expect(keysOf(pane, "0")).toEqual(["SHOP-41", "SHOP-44", "SHOP-47"]);
    expect(keysOf(pane, "1")).toEqual(["SHOP-38", "SHOP-39"]);
    expect(pane.get('[data-column="1"] header').text()).toContain("2/3");
  });
  it("moves through the workflow with the keyboard and says the steps", async () => {
    const pane = await board();
    // From Doing to Test there is a step in between.
    await press(pane, "SHOP-38", "ArrowRight", true);
    expect(keysOf(pane, "2")).toEqual(["SHOP-38", "SHOP-35"]);
    expect(sent("board_move")[0]).toMatchObject({ accountId: "ba-jira", boardId: "7", request: { cardId: "SHOP-38", allowDone: false, target: { columnId: "2", beforeId: "SHOP-35" } } });
    await until(() => expect(useUi().toasts.at(-1)?.body).toBe("In progress → Review → Test"));
    expect(document.activeElement?.getAttribute("data-card")).toBe("SHOP-38");
  });
  it("a refused move puts the card back and says why", async () => {
    const pane = await board();
    await press(pane, "SHOP-47", "ArrowRight", true);
    expect(keysOf(pane, "1")).toContain("SHOP-47");
    await until(() => expect(useUi().toasts.at(-1)?.error?.code).toBe("permissionDenied"));
    await nextTick();
    expect(keysOf(pane, "0")).toEqual(["SHOP-41", "SHOP-44", "SHOP-47"]);
  });
  it("reorders in the same column, and does nothing at the edge", async () => {
    const pane = await board();
    await press(pane, "SHOP-41", "ArrowUp", true);
    expect(sent("board_move")).toEqual([]);
    await press(pane, "SHOP-41", "ArrowDown", true);
    expect(keysOf(pane, "0")).toEqual(["SHOP-44", "SHOP-41", "SHOP-47"]);
    expect(sent("board_move")[0]).toMatchObject({ request: { target: { columnId: "0", beforeId: "SHOP-47" } } });
  });
  it("is dragged with the pointer, and Escape gives up", async () => {
    const pane = await board();
    const column = pane.get('[data-column="1"]').element;
    document.elementFromPoint = () => column;
    const point = (type: string, x: number, on: EventTarget = window) => on.dispatchEvent(new PointerEvent(type, { bubbles: true, button: 0, clientX: x, clientY: 50, pointerType: "mouse" }));
    const card = pane.get('[data-card="SHOP-44"]').element;
    point("pointerdown", 10, card);
    point("pointermove", 200);
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    point("pointerup", 200);
    expect(sent("board_move")).toEqual([]);
    point("pointerdown", 10, card);
    point("pointermove", 200);
    point("pointerup", 200);
    await nextTick();
    expect(keysOf(pane, "1")).toEqual(["SHOP-38", "SHOP-39", "SHOP-44"]);
    expect(sent("board_move")[0]).toMatchObject({ request: { cardId: "SHOP-44", target: { columnId: "1", beforeId: null, afterId: "SHOP-39" } } });
  });
  it("a move that needs an answer opens the question with where the card is", async () => {
    const pane = await board();
    await press(pane, "SHOP-35", "ArrowRight", true);
    await until(() => expect(dialog("boardMove")).toBeDefined());
    const props = dialog("boardMove")!;
    expect(props.stop.type).toBe("fields");
    expect(props.card.status.name).toBe("Test");
    await nextTick();
    expect(keysOf(pane, "2")).toEqual(["SHOP-35"]);
  });
  it("filters without losing the count of the limit", async () => {
    const pane = await board();
    await pane.get("[role=toolbar] input").setValue("coupon");
    expect(pane.findAll("[data-card]").length).toBe(1);
    expect(pane.get('[data-column="1"] header').text()).toContain("2/3");
  });
  it("keeps the old data when the refresh fails, and says so", async () => {
    const pane = await board();
    handlers.board_open = () => {
      throw { code: "network", message: "", detail: null };
    };
    await pane.get('[aria-label="Refresh"]').trigger("click");
    await until(() => expect(pane.text()).toContain("Could not refresh"));
    expect(pane.findAll("[data-card]").length).toBeGreaterThan(3);
  });
  it("opens a card with its comments, and sends another", async () => {
    const pane = await board();
    await pane.get('[data-card="SHOP-41"]').trigger("click");
    await until(() => expect(pane.get("aside").text()).toContain("Bea Lindqvist"));
    const text = pane.get("aside form textarea");
    await text.setValue("Fixed in the branch");
    await text.trigger("keydown", { key: "Enter", ctrlKey: true });
    await until(() => expect(sent("board_comment")).toEqual([{ accountId: "ba-jira", cardId: "SHOP-41", markdown: "Fixed in the branch" }]));
    await until(() => expect((text.element as HTMLTextAreaElement).value).toBe(""));
  });
});

describe("a board with lanes", () => {
  const lane = (pane: Pane, column: string, id: string) => pane.findAll(`[data-column="${column}"] [data-lane="${id}"] [data-card]`).map((c) => c.attributes("data-card"));
  it("moves between columns without leaving the lane, and between lanes at the edge", async () => {
    const pane = await board("bl-stock");
    expect(lane(pane, "Work", "ln0")).toEqual(["202"]);
    expect(lane(pane, "Work", "ln1")).toEqual(["203"]);
    // The whole board, with every sprint: a card without one is there too.
    expect(lane(pane, "Check", "ln0")).toEqual(["204"]);
    await press(pane, "203", "ArrowRight", true);
    expect(lane(pane, "Check", "ln1")).toEqual(["203"]);
    expect(sent("board_move")[0]).toMatchObject({ request: { target: { columnId: "Check", laneId: null, beforeId: null, afterId: null } } });
    await until(() => expect(pane.get('[data-card="203"]').attributes("aria-busy")).not.toBe("true"));
    await until(async () => {
      await press(pane, "203", "ArrowUp", true);
      expect(sent("board_move")[1]).toMatchObject({ request: { target: { columnId: "Check", laneId: "ln0", afterId: "204" } } });
    });
    expect(lane(pane, "Check", "ln0")).toEqual(["204", "203"]);
  });
  it("is dragged to another lane", async () => {
    const pane = await board("bl-stock");
    const column = pane.get('[data-column="Closed"]').element;
    document.elementFromPoint = () => column;
    column.querySelectorAll("[data-lane]").forEach((l, i) => (l.getBoundingClientRect = () => new DOMRect(0, i * 100, 200, 100)));
    const point = (type: string, x: number, y: number, on: EventTarget = window) => on.dispatchEvent(new PointerEvent(type, { bubbles: true, button: 0, clientX: x, clientY: y, pointerType: "mouse" }));
    point("pointerdown", 10, 10, pane.get('[data-card="201"]').element);
    point("pointermove", 200, 150);
    point("pointerup", 200, 150);
    await nextTick();
    expect(lane(pane, "Closed", "ln1")).toEqual(["201"]);
    expect(sent("board_move")[0]).toMatchObject({ request: { cardId: "201", target: { columnId: "Closed", laneId: "ln1" } } });
  });
  it("the panel offers the columns, though the state of the card is another", async () => {
    const pane = await board("bl-stock");
    await pane.get('[data-card="202"]').trigger("click");
    await until(() => expect(pane.get("aside").text()).toContain("Default lane"));
    expect(pane.get("aside").text()).toContain("Work");
    expect(pane.get("aside").text()).not.toContain("Active");
  });
});

describe("the parts of a card", () => {
  const panel = async (linkId: string, id: string) => {
    const pane = await board(linkId);
    await pane.get(`[data-card="${id}"]`).trigger("click");
    await until(() => expect(pane.get("aside").text()).toContain("Attachments"));
    return { pane, side: pane.get("aside") };
  };
  it("checks an item, and leaves the box as it is when it is refused", async () => {
    const { side } = await panel("bl-home", "t-1");
    const box = () => side.findAll("section[aria-label=Checklist] li [role=checkbox]")[1];
    expect(side.text()).toContain("1/2");
    await box().trigger("click");
    await until(() => expect(side.text()).toContain("2/2"));
    expect(sent("board_checklist")).toEqual([{ accountId: "ba-trello", cardId: "t-1", change: { type: "check", itemId: "i2", done: true } }]);
    handlers.board_checklist = () => {
      throw { code: "permissionDenied", message: "", detail: null };
    };
    await box().trigger("click");
    await until(() => expect(useUi().toasts.at(-1)?.error?.code).toBe("permissionDenied"));
    await until(() => expect(box().attributes("aria-checked")).toBe("true"));
    expect(side.text()).toContain("2/2");
  });
  it("creates another checklist with the name that was typed", async () => {
    const { side } = await panel("bl-home", "t-1");
    await side.get('[aria-label="New checklist"]').trigger("click");
    dialog("prompt")!.resolve("After the truck");
    await until(() => expect(side.text()).toContain("After the truck"));
    expect(side.text()).toContain("Before the truck");
    expect(sent("board_checklist")[0]).toMatchObject({ change: { type: "create", name: "After the truck" } });
  });
  it("creates a subtask and opens one of this board", async () => {
    const { pane, side } = await panel("bl-shop", "SHOP-41");
    await side.get('[aria-label="New subtask"]').setValue("Write the test");
    await side.get('section[aria-label="Subtasks"] form').trigger("submit");
    await until(() => expect(side.get('section[aria-label="Subtasks"]').text()).toContain("0/2"));
    expect(sent("board_child_add")).toEqual([{ accountId: "ba-jira", boardId: "7", cardId: "SHOP-41", title: "Write the test" }]);
    await side.get('section[aria-label="Subtasks"] li button').trigger("click");
    await until(() => expect(pane.get("aside section").attributes("aria-label")).toBe("SHOP-39"));
  });
  it("attaches, saves and shows a picture", async () => {
    Object.assign(handlers, { "plugin:dialog|open": () => "C:/here/log.txt", "plugin:dialog|save": () => "C:/there/steps.pdf" });
    const { side } = await panel("bl-shop", "SHOP-41");
    await side.get('[aria-label="Attach a file"]').trigger("click");
    await until(() => expect(side.text()).toContain("log.txt"));
    expect(sent("board_attach")).toEqual([{ accountId: "ba-jira", boardId: "7", cardId: "SHOP-41", path: "C:/here/log.txt" }]);
    expect(side.find('[aria-label="Show steps.pdf"]').exists()).toBe(false);
    await side.get('[aria-label="Save steps.pdf"]').trigger("click");
    await until(() => expect(sent("board_attachment_save")).toEqual([{ accountId: "ba-jira", boardId: "7", cardId: "SHOP-41", attachmentId: "f2", path: "C:/there/steps.pdf" }]));
    await side.get('[aria-label="Show receipt.png"]').trigger("click");
    await until(() => expect(side.get("img[alt='receipt.png']").attributes("src")).toMatch(/^blob:/));
    await side.get('[aria-label="Hide receipt.png"]').trigger("click");
    expect(side.find("img[alt='receipt.png']").exists()).toBe(false);
  });
  it("reads the history only when it is opened", async () => {
    const { side } = await panel("bl-shop", "SHOP-41");
    expect(sent("board_history")).toEqual([]);
    const history = side.get('section[aria-label="History"]');
    await history.get("button").trigger("click");
    await until(() => expect(history.text()).toContain("Status: To do → In progress"));
    expect(history.text()).toContain("Assignee: – → Alex Moreau");
    expect(history.text()).toContain("Story points: 2 → 3");
  });
  it("mentions someone with the keyboard", async () => {
    const { side } = await panel("bl-shop", "SHOP-41");
    const text = side.get<HTMLTextAreaElement>("[role=combobox][aria-label='New comment']");
    await text.setValue("Look, @bea");
    await until(() => expect(side.findAll("[role=listbox][aria-label='People to mention'] [role=option]").map((o) => o.text())).toEqual(["Bea Lindqvist"]));
    await text.trigger("keydown", { key: "Enter" });
    await until(() => expect(text.element.value).toBe("Look, [@Bea Lindqvist](mention:u2) "));
    expect(sent("board_comment")).toEqual([]);
  });
  it("filters by type", async () => {
    const pane = await board();
    const types = pane.findAllComponents(UiSelect).find((s) => s.props("label") === "Type")!;
    (types as VueWrapper).vm.$emit("update:modelValue", "1");
    await nextTick();
    expect(pane.findAll("[data-card]").map((c) => c.attributes("data-card"))).toContain("SHOP-30");
    expect(pane.find('[data-card="SHOP-38"]').exists()).toBe(false);
  });
  it("N starts a card in the column of the focus, and never while typing", async () => {
    const pane = await board();
    await pane.get("[role=toolbar] input").trigger("keydown", { key: "n" });
    expect(dialog("boardCardNew")).toBeUndefined();
    await press(pane, "SHOP-35", "n");
    expect(dialog("boardCardNew")).toMatchObject({ columnId: "2" });
  });
});

const click = (text: string) => [...document.querySelectorAll<HTMLButtonElement>("[role=dialog] button")].find((b) => b.textContent.trim() === text)!.click();

describe("a move that stopped", () => {
  const link = boardEntities().boardLink[0];
  const at = { id: "4", name: "Test", category: "doing" as const };
  const done = { id: "5", name: "Done", category: "done" as const };
  const card = { id: "SHOP-35", key: "SHOP-35", title: "Invoice", status: at } as CardSummary;
  const request: MoveRequest = { cardId: "SHOP-35", target: { columnId: "3", statusId: null, laneId: null, beforeId: null, afterId: null }, fields: {}, allowDone: false, nextId: null };
  const ask = (stop: DialogMap["boardMove"]["stop"]) => {
    const onMoved = vi.fn();
    const w = mount(MoveDialog, { global, attachTo: document.body, props: { link, card, request, stop, columns: [], onMoved } });
    open.push(() => w.unmount());
    return { w, onMoved };
  };
  it("asks before a conclusion and keeps the step that was chosen", async () => {
    let n = 0;
    handlers.board_move = () => (n++ ? { card, steps: [], stop: null } : { card, steps: [], stop: { type: "confirmDone", status: done } });
    const { w } = ask({ type: "choose", options: [{ id: "31", name: "Close", to: done, fields: [] }] });
    await nextTick();
    document.querySelector<HTMLInputElement>("[role=dialog] input[type=radio]")!.click();
    await nextTick();
    click("Continue");
    await until(() => expect(document.body.textContent).toContain("counts as done"));
    expect(sent("board_move")[0]).toMatchObject({ request: { nextId: "31", allowDone: false } });
    click("Go through it anyway");
    await until(() => expect(w.emitted("close")).toBeTruthy());
    expect(sent("board_move")[1]).toMatchObject({ request: { nextId: "31", allowDone: true } });
  });
  it("does not go on without the required field", async () => {
    ask({ type: "fields", transition: { id: "4-5", name: "Done", to: done, fields: [{ id: "resolution", name: "Resolution", kind: "text", required: true, options: [] }] } });
    await nextTick();
    click("Continue");
    await nextTick();
    expect(sent("board_move")).toEqual([]);
    expect(document.body.textContent).toContain("Resolution");
  });
});

describe("a new card", () => {
  it("goes to the last sprint and the column asked, and remembers the choices", async () => {
    const entities = useEntities();
    const link = { ...entities.lists.boardLink[0], lastSprintId: "s11" };
    entities.lists.boardLink = [link];
    const core = boardsMock({ fail: () => undefined as never }) as Record<string, (a: Args) => Promise<unknown>>;
    const onCreated = vi.fn<(result: CreateResult) => void>();
    const w = mount(NewCardDialog, { global, attachTo: document.body, props: { link, board: (await core.board_open({ boardId: "7" })) as DialogMap["boardCardNew"]["board"], columnId: "2", sprintId: null, onCreated } });
    open.push(() => w.unmount());
    await until(() => expect(document.querySelector<HTMLButtonElement>("[role=dialog] button[type=submit]")?.disabled).toBe(false));
    const title = document.querySelector<HTMLInputElement>("[role=dialog] form input")!;
    title.value = "Try the new form";
    title.dispatchEvent(new Event("input"));
    await nextTick();
    document.querySelector<HTMLFormElement>("[role=dialog] form")!.requestSubmit();
    await until(() => expect(onCreated).toHaveBeenCalled());
    expect(sent("board_card_create")[0].card as NewCard).toMatchObject({ title: "Try the new form", sprintId: "s11", target: { columnId: "2" }, projectId: "7", typeId: "3" });
    expect(sent("entity_save")[0]).toMatchObject({ kind: "boardLink", value: { lastSprintId: "s11", lastProjectId: "7", lastTypeId: "3" } });
    expect(onCreated.mock.calls[0][0].card.status.name).toBe("Test");
  });
  it("stays open to create another", async () => {
    const link = useEntities().lists.boardLink[0];
    const core = boardsMock({ fail: () => undefined as never }) as Record<string, (a: Args) => Promise<unknown>>;
    const onCreated = vi.fn();
    const w = mount(NewCardDialog, { global, attachTo: document.body, props: { link, board: (await core.board_open({ boardId: "7" })) as DialogMap["boardCardNew"]["board"], columnId: "0", sprintId: "s10", onCreated } });
    open.push(() => w.unmount());
    await until(() => expect(document.querySelector<HTMLButtonElement>("[role=dialog] button[type=submit]")?.disabled).toBe(false));
    [...document.querySelectorAll<HTMLElement>("[role=dialog] label")].find((l) => l.textContent.trim() === "Create another")!.click();
    const title = document.querySelector<HTMLInputElement>("[role=dialog] form input")!;
    for (const name of ["First", "Second"]) {
      title.value = name;
      title.dispatchEvent(new Event("input"));
      await nextTick();
      document.querySelector<HTMLFormElement>("[role=dialog] form")!.requestSubmit();
      await until(() => expect(title.value).toBe(""));
    }
    expect(sent("board_card_create").map((a) => (a.card as NewCard).title)).toEqual(["First", "Second"]);
    expect(onCreated).toHaveBeenCalledTimes(2);
    expect(w.emitted("close")).toBeUndefined();
  });
});
