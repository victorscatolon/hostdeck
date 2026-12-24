import { defineStore } from "pinia";
import { computed, ref } from "vue";
import type { ActiveForward } from "@/ipc/bindings/ActiveForward";
import type { Forward } from "@/ipc/bindings/Forward";
import * as ipc from "@/ipc/commands";

export const useForwards = defineStore("forwards", () => {
  const active = ref<ActiveForward[]>([]);
  const starting = ref(new Set<string>());
  const byId = computed(() => new Map(active.value.map((f) => [f.id, f])));

  const set = (list: ActiveForward[]) => (active.value = list);
  const load = async () => set(await ipc.forwardList());
  async function start(forward: Forward) {
    starting.value.add(forward.id);
    try {
      const started = await ipc.forwardStart(forward);
      set([...active.value.filter((f) => f.id !== started.id), started]);
    } finally {
      starting.value.delete(forward.id);
    }
  }
  async function stop(id: string) {
    await ipc.forwardStop(id);
    set(active.value.filter((f) => f.id !== id));
  }
  return { active, starting, byId, set, load, start, stop };
});
