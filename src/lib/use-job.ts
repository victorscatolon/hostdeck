import { ref } from "vue";
import type { JobProgress } from "@/ipc/bindings/JobProgress";
import { opCancel } from "@/ipc/commands";
import { useSubmit } from "./use-form";

/** Long operation with progress and cancellation by `opId`. */
export function useJob() {
  const { busy, error, submit } = useSubmit();
  const progress = ref<JobProgress | null>(null);
  const done = ref(false);
  let opId = "";
  const run = (action: (opId: string, onProgress: (p: JobProgress) => void) => Promise<unknown>) => {
    opId = crypto.randomUUID();
    progress.value = null;
    done.value = false;
    return submit(async () => {
      await action(opId, (p) => (progress.value = p));
      done.value = true;
    });
  };
  const cancel = () => (busy.value ? opCancel(opId) : Promise.resolve());
  return { busy, error, progress, done, run, cancel };
}
