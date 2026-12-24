import { defineStore } from "pinia";
import { computed, shallowRef } from "vue";
import type { TransferInfo } from "@/ipc/bindings/TransferInfo";
import type { TransferRequest } from "@/ipc/bindings/TransferRequest";
import type { TransferState } from "@/ipc/bindings/TransferState";
import * as ipc from "@/ipc/commands";
import { useUi } from "./ui";

const LIVE = new Set<TransferState>(["queued", "scanning", "running", "paused", "conflict"]);
export const isLive = (t: TransferInfo) => LIVE.has(t.state);

type Listener = (item: TransferInfo) => void;

export const useTransfers = defineStore("transfers", () => {
  const items = shallowRef(new Map<string, TransferInfo>());
  const list = computed(() => [...items.value.values()].reverse());
  const live = computed(() => list.value.filter(isLive));
  const conflicts = computed(() => list.value.filter((t) => t.state === "conflict"));
  const failed = computed(() => list.value.filter((t) => t.state === "failed"));
  const speed = computed(() => live.value.reduce((a, t) => a + (t.state === "running" ? t.bytesPerSecond : 0), 0));
  const listeners = new Set<Listener>();

  function apply(updates: TransferInfo[]) {
    const next = new Map(items.value);
    const finished: TransferInfo[] = [];
    let conflict = false;
    for (const u of updates) {
      const before = next.get(u.id);
      if (u.state === "conflict" && before?.state !== "conflict") conflict = true;
      if (u.state === "done" && before && before.state !== "done") finished.push(u);
      next.set(u.id, u);
    }
    items.value = next;
    // Um conflito espera decisão: a fila precisa aparecer sozinha.
    if (conflict) useUi().dockOpen = true;
    for (const f of finished) for (const l of listeners) l(f);
  }
  let subscribed = false;
  async function subscribe() {
    if (subscribed) return;
    subscribed = true;
    try {
      await ipc.transferSubscribe(apply);
    } catch (e) {
      subscribed = false;
      throw e;
    }
  }
  /** Avisa quando uma transferência termina (para atualizar a pasta de destino). */
  function onDone(listener: Listener) {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }
  async function enqueue(requests: TransferRequest[]) {
    if (requests.length) await ipc.transferEnqueue(requests);
  }
  async function clearFinished() {
    await ipc.transferClearFinished();
    items.value = new Map([...items.value].filter(([, t]) => isLive(t)));
  }
  return { items, list, live, conflicts, failed, speed, apply, subscribe, onDone, enqueue, clearFinished };
});
