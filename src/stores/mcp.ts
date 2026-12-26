/** Server for the AI agents: state, permissions, what waits for the user and the log. */
import { defineStore } from "pinia";
import { computed, ref, shallowRef, watch } from "vue";
import type { McpActivity } from "@/ipc/bindings/McpActivity";
import type { McpAnswer } from "@/ipc/bindings/McpAnswer";
import type { McpConfig } from "@/ipc/bindings/McpConfig";
import type { McpStatus } from "@/ipc/bindings/McpStatus";
import { mcpActivity, mcpActivityClear, mcpAnswer, mcpConfigGet, mcpConfigSet, mcpStart, mcpStatus, mcpStop } from "@/ipc/commands";
import { askAttention } from "@/lib/window";
import { useVault } from "./vault";

/** As many as the core keeps. */
const MAX_LOG = 500;

export const useMcp = defineStore("mcp", () => {
  const status = shallowRef<McpStatus | null>(null);
  const config = shallowRef<McpConfig | null>(null);
  /** Newest first. */
  const log = shallowRef<McpActivity[]>([]);
  const question = computed(() => status.value?.pending[0] ?? null);
  const busy = ref(false);

  /** Only the answer to the last question counts, as an older one may arrive later. */
  let turn = 0;
  let saving: Promise<unknown> = Promise.resolve();
  async function refresh() {
    const own = ++turn;
    await saving;
    const [s, c] = await Promise.all([mcpStatus(), mcpConfigGet()]);
    if (own !== turn || !useVault().ready) return;
    const known = new Set(status.value?.pending.map((p) => p.id));
    status.value = s;
    config.value = c;
    if (s.pending.some((p) => !known.has(p.id))) void askAttention().catch(() => undefined);
  }
  async function load() {
    await refresh();
    const all = await mcpActivity();
    if (!useVault().ready) return;
    // What arrived by event, or by another reading, meanwhile is newer.
    const live = new Set(log.value.map((a) => a.id));
    const old = all.filter((a) => !live.has(a.id));
    log.value = [...log.value, ...old].sort((a, b) => b.at - a.at).slice(0, MAX_LOG);
  }
  function record(item: McpActivity) {
    const at = log.value.findIndex((a) => a.id === item.id);
    log.value = at < 0 ? [item, ...log.value].slice(0, MAX_LOG) : log.value.with(at, item);
  }

  /** Applies at once; a failure goes back to what the core has. */
  async function save(next: McpConfig) {
    turn++;
    config.value = next;
    const before = saving;
    const own = before.then(() => mcpConfigSet(next));
    saving = own.catch(() => undefined);
    try {
      await own;
    } catch (e) {
      await refresh();
      throw e;
    }
  }
  async function run(action: () => Promise<void>) {
    busy.value = true;
    try {
      await saving;
      await action();
      await refresh();
    } finally {
      busy.value = false;
    }
  }
  const start = () => run(mcpStart);
  const stop = () => run(mcpStop);
  async function answer(id: string, value: McpAnswer) {
    // Off the screen at once, so that a second click does not answer the next one.
    if (status.value) status.value = { ...status.value, pending: status.value.pending.filter((p) => p.id !== id) };
    await mcpAnswer(id, value);
  }
  async function clear() {
    await mcpActivityClear();
    log.value = await mcpActivity();
  }

  // Names, commands and paths do not stay on the screen of a locked vault.
  watch(() => useVault().ready, (ready) => {
    if (ready) return;
    turn++;
    status.value = null;
    config.value = null;
    log.value = [];
  }, { flush: "sync" });

  return { status, config, log, question, busy, load, refresh, record, save, start, stop, answer, clear };
});
