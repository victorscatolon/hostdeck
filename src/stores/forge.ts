/** What asks for attention in every git account. Only in memory: it is dropped when the vault locks. */
import { defineStore } from "pinia";
import { t } from "@/i18n";
import { computed, effectScope, ref, shallowReactive, watch, type EffectScope } from "vue";
import type { ForgeInbox } from "@/ipc/bindings/ForgeInbox";
import { forgeInbox, forgeTest, forgeThreads, syncNow } from "@/ipc/commands";
import { healthOf } from "@/lib/forge/accounts";
import { useLoad } from "@/lib/forge/load";
import { newsOf, noticeOf, openNotice } from "@/lib/forge/notices";
import { announce, onNoticeOpen } from "@/lib/notifications";
import { newId } from "@/lib/layout";
import { useDocumentVisible, useRefreshClock } from "@/lib/observe/refresh";
import { useEntities } from "./entities";
import { useSync } from "./sync";
import { useVault } from "./vault";

const ON_SCREEN_SECS = 60;
const BACKGROUND_SECS = 180;
/** How many turns a server that does not answer is left alone, at most. */
const MAX_SKIPPED = 4;

type Watched = { scope: EffectScope; key: string; failures: number; skip: number; /** The sync was already asked for a newer token. */ synced: boolean; checked: boolean } & ReturnType<typeof useLoad<ForgeInbox>>;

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
    watched.set(id, { scope, key, failures: 0, skip: 0, synced: false, checked: false, ...load });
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
    const before = one.data.value;
    await one.load(auto);
    if (watched.get(id) !== one) return;
    if (one.error.value?.code === "authFailed" && !one.synced && (await newerToken(one))) await one.load(auto);
    if (watched.get(id) !== one) return;
    one.failures = one.error.value ? one.failures + 1 : 0;
    one.skip = Math.min(MAX_SKIPPED, Math.max(0, one.failures - 1));
    if (one.error.value) return;
    one.synced = false;
    const after = one.data.value;
    if (before && after && before !== after) void tell(id, before, after).catch(() => undefined);
    if (!one.checked) {
      one.checked = true;
      void learnExpiry(id).catch(() => undefined);
    }
  }
  /** Another device may have replaced the token. Once per refusal: the sync does not change by itself. */
  async function newerToken(one: Watched) {
    one.synced = true;
    const status = useSync().status;
    if (!status?.provider || !status.includeSecrets) return false;
    return syncNow().then(() => true, () => false);
  }
  const accountOf = (id: string) => entities.lists.forgeAccount.find((a) => a.id === id);
  async function tell(id: string, before: ForgeInbox, after: ForgeInbox) {
    const account = accountOf(id);
    if (!account) return;
    const news = await newsOf(before, after, account, (pull) => forgeThreads(id, pull, false, newId()));
    if (accountOf(id)) await announce("git", news.map((n) => noticeOf(account, n)), (n) => t("forge.notice.many", { n }));
  }
  /** Saved without a test, or replaced on the site: the end of the token is not known. */
  async function learnExpiry(id: string) {
    const saved = accountOf(id);
    if (!saved || saved.tokenExpiresOn) return;
    const { tokenExpiresOn } = await forgeTest(saved, null, newId());
    const now = accountOf(id);
    if (tokenExpiresOn && now && !now.tokenExpiresOn && now.secretId === saved.secretId) await entities.save("forgeAccount", { ...now, tokenExpiresOn });
  }
  onNoticeOpen("git", openNotice);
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
