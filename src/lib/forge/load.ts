/** Asks the core for something of an account, one request at a time, keeping the last answer. */
import { onScopeDispose, ref, shallowRef } from "vue";
import type { AppError } from "@/ipc/bindings/AppError";
import { opCancel } from "@/ipc/commands";
import { toAppError } from "../errors";
import { newId } from "../layout";

/**
 * `connect`: someone is waiting, so an SSH connection may be opened. The automatic refresh never does it.
 * `alsoOp` gives the id of one more call, for who makes several at once: they are cancelled together.
 */
export type Ask<T> = (connect: boolean, opId: string, alsoOp: () => string) => Promise<T>;

export function useLoad<T>(ask: Ask<T>) {
  const data = shallowRef<T | null>(null);
  const error = shallowRef<AppError | null>(null);
  const at = ref<number | null>(null);
  const busy = ref(false);
  let current: { opIds: string[]; auto: boolean } | null = null;

  function cancel() {
    for (const id of current?.opIds ?? []) void opCancel(id).catch(() => undefined);
    current = null;
    busy.value = false;
  }
  async function load(auto = false) {
    // An automatic request gives way to whatever is running.
    if (auto && current) return;
    cancel();
    const mine = { opIds: [newId()], auto };
    const alsoOp = () => {
      const id = newId();
      mine.opIds.push(id);
      return id;
    };
    current = mine;
    busy.value = true;
    try {
      const answer = await ask(!auto, mine.opIds[0], alsoOp);
      if (current !== mine) return;
      data.value = answer;
      error.value = null;
      at.value = Date.now();
    } catch (e) {
      if (current === mine) error.value = toAppError(e);
    } finally {
      if (current === mine) {
        current = null;
        busy.value = false;
      }
    }
  }
  function reset() {
    cancel();
    data.value = null;
    error.value = null;
    at.value = null;
  }
  onScopeDispose(cancel);
  return { data, error, at, busy, load, cancel, reset };
}
