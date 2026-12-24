import { ref } from "vue";
import type { AppError } from "@/ipc/bindings/AppError";
import { toAppError } from "./errors";

/** Envio de formulário: trava duplo clique e guarda o erro para mostrar no próprio diálogo. */
export function useSubmit() {
  const busy = ref(false);
  const error = ref<AppError | null>(null);
  async function submit(action: () => Promise<void>) {
    if (busy.value) return;
    busy.value = true;
    error.value = null;
    try {
      await action();
    } catch (e) {
      const failure = toAppError(e);
      if (failure.code !== "cancelled") error.value = failure;
    } finally {
      busy.value = false;
    }
  }
  return { busy, error, submit };
}
