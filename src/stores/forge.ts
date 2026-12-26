/** What asks for attention in every git account. Only in memory: it is dropped when the vault locks. */
import { defineStore } from "pinia";
import { computed, effectScope, ref, shallowReactive, watch, type EffectScope } from "vue";
import type { ForgeInbox } from "@/ipc/bindings/ForgeInbox";
import { forgeInbox } from "@/ipc/commands";
import { healthOf } from "@/lib/forge/accounts";
import { useLoad } from "@/lib/forge/load";
import { useDocumentVisible, useRefreshClock } from "@/lib/observe/refresh";
import { useEntities } from "./entities";
import { useVault } from "./vault";

const ON_SCREEN_SECS = 60;
const BACKGROUND_SECS = 180;
/** How many turns a server that does not answer is left alone, at most. */
const MAX_SKIPPED = 4;

type Watched = { scope: EffectScope; key: string; failures: number; skip: number } & ReturnType<typeof useLoad<ForgeInbox>>;

export const useForge = defineStore("forge", () => {
  const entities = useEntities();
  const vault = useVault();
  const windowVisible = useDocumentVisible();
  const watched = shallowReactive(new Map<string, Watched>());
  /** Pages showing the inbox now. */
  const viewers = ref(0);

  function follow(id: string, key: string) {
    const scope = effectScope(true);
    const load = scope.run(() => useLoad((connect, opId) => forgeInbox(id, connect, opId)))!;
    watched.set(id, { scope, key, failures: 0, skip: 0, ...load });
    void ask(id, true);
  }
  function drop(id: string) {
    watched.get(id)?.scope.stop();
    watched.delete(id);
  }
  async function ask(id: string, auto: boolean) {
    const one = watched.get(id);
    if (!one) return;
    if (auto && one.skip > 0) {
      one.skip--;
      return;
    }
    await one.load(auto);
    if (watched.get(id) !== one) return;
    one.failures = one.error.value ? one.failures + 1 : 0;
    one.skip = Math.min(MAX_SKIPPED, Math.max(0, one.failures - 1));
  }
  const refresh = (auto = false) => Promise.all([...watched.keys()].map((id) => ask(id, auto)));

  // A changed address, route or token starts over; a new name or colour does not.
  watch(
    () => (vault.ready ? entities.lists.forgeAccount.map((a) => [a.id, JSON.stringify([a.kind, a.url, a.hostId, a.secretId, a.caCertPath, a.allowPlainHttp])] as const) : []),
    (accounts) => {
      const now = new Map(accounts);
      for (const [id, one] of [...watched]) if (now.get(id) !== one.key) drop(id);
      for (const [id, key] of now) if (!watched.has(id)) follow(id, key);
    },
    { immediate: true },
  );
  const seconds = computed(() => (viewers.value > 0 && windowVisible.value ? ON_SCREEN_SECS : BACKGROUND_SECS));
  useRefreshClock(seconds, computed(() => watched.size > 0), () => void refresh(true));
  // The VPN may be back: asks at once those that were not answering.
  const wake = () => {
    for (const [id, one] of watched) {
      if (healthOf(one.error.value) !== "offline") continue;
      one.skip = 0;
      void ask(id, true);
    }
  };
  window.addEventListener("focus", wake);
  window.addEventListener("online", wake);

  const inboxes = computed(() => new Map([...watched].flatMap(([id, one]) => (one.data.value ? [[id, one.data.value] as const] : []))));
  const count = computed(() => [...inboxes.value.values()].reduce((n, i) => n + i.items.length + i.mentions.length, 0));
  const busy = computed(() => [...watched.values()].some((w) => w.busy.value));
  const errorOf = (id: string) => watched.get(id)?.error.value ?? null;
  const loadedAt = (id: string) => watched.get(id)?.at.value ?? null;
  /** To be called when a page appears; returns how to say it went away. */
  function view() {
    viewers.value++;
    let left = false;
    return () => {
      if (!left) viewers.value--;
      left = true;
    };
  }
  return { inboxes, count, busy, errorOf, loadedAt, refresh, ask, view };
});
