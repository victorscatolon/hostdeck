import { defineStore } from "pinia";
import { ref } from "vue";
import type { SyncStatus } from "@/ipc/bindings/SyncStatus";
import * as ipc from "@/ipc/commands";

export const useSync = defineStore("sync", () => {
  const status = ref<SyncStatus | null>(null);
  const set = (s: SyncStatus) => (status.value = s);
  const load = async () => set(await ipc.syncStatus());
  return { status, set, load };
});
