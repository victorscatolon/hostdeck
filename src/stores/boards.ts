import { defineStore } from "pinia";
import { reactive, ref, shallowRef, watch } from "vue";
import type { BoardCapabilities } from "@/ipc/bindings/BoardCapabilities";
import type { BoardTool } from "@/ipc/bindings/BoardTool";
import type { BoardUser } from "@/ipc/bindings/BoardUser";
import { boardCapabilities, boardTest } from "@/ipc/commands";
import { newId } from "@/lib/layout";
import { useEntities } from "./entities";
import { useVault } from "./vault";

const NONE: BoardCapabilities = { flag: "label", sprints: false, lanes: false, cardTypes: false, priorities: false, manyAssignees: false, checklists: false, subtasks: false, appKey: null };

/** What is shared by the boards that are open. The cards stay with each pane. */
export const useBoards = defineStore("boards", () => {
  const entities = useEntities();
  const vault = useVault();
  const capabilities = shallowRef<Partial<Record<BoardTool, BoardCapabilities>>>({});
  let asked: Promise<void> | null = null;
  const loadCapabilities = () =>
    (asked ??= boardCapabilities().then(
      (found) => void (capabilities.value = found),
      (e: unknown) => {
        asked = null;
        throw e;
      },
    ));
  const can = (tool: BoardTool | undefined) => (tool && capabilities.value[tool]) ?? NONE;

  /** Owner of the token of each account. */
  const people = ref(new Map<string, BoardUser>());
  async function whoAmI(accountId: string): Promise<BoardUser | null> {
    const known = people.value.get(accountId);
    if (known) return known;
    const account = entities.lists.boardAccount.find((a) => a.id === accountId);
    if (!account) return null;
    const me = await boardTest(account, null, newId());
    people.value.set(accountId, me);
    return me;
  }
  /** Comments being written, by account and card, kept while the panel is closed. */
  const drafts = reactive(new Map<string, string>());

  watch(() => entities.lists.boardAccount, () => people.value.clear());
  watch(
    () => vault.ready,
    (ready) => {
      if (ready) return;
      people.value.clear();
      drafts.clear();
    },
  );
  return { capabilities, loadCapabilities, can, people, whoAmI, drafts };
});
