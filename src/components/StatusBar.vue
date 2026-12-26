<script setup lang="ts">
import { ArrowDownUp, CircleArrowUp, Lock, Network, RefreshCw, TriangleAlert } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { formatBytes } from "@/lib/format";
import { paneInfo } from "@/lib/pane-info";
import { compact } from "@/lib/platform";
import { vTip } from "@/lib/tooltip";
import { useConnections } from "@/stores/connections";
import { useEntities } from "@/stores/entities";
import { useForwards } from "@/stores/forwards";
import { useSync } from "@/stores/sync";
import { useTabs } from "@/stores/tabs";
import { useTransfers } from "@/stores/transfers";
import { useUi } from "@/stores/ui";
import { useUpdates } from "@/stores/updates";
import { useVault } from "@/stores/vault";
import StateDot from "./StateDot.vue";

const tabs = useTabs();
const connections = useConnections();
const entities = useEntities();
const forwards = useForwards();
const transfers = useTransfers();
const sync = useSync();
const ui = useUi();
const vault = useVault();
const updates = useUpdates();
const { t } = useI18n();

const info = computed(() => (tabs.activeLeaf ? paneInfo(tabs.activeLeaf.pane) : null));
const connection = computed(() => {
  const id = info.value?.hostId;
  return id ? { name: entities.hostById.get(id)?.name ?? "", state: connections.stateOf(id), latency: connections.byHost.get(id)?.latencyMs ?? null } : null;
});
const online = computed(() => [...connections.byHost.values()].filter((c) => c.state.state === "connected").length);
const transferText = computed(() => {
  if (transfers.conflicts.length) return t("status.conflicts", { n: transfers.conflicts.length }, transfers.conflicts.length);
  if (transfers.live.length) return `${t("status.transfers", { n: transfers.live.length }, transfers.live.length)} · ${formatBytes(transfers.speed)}/s`;
  if (transfers.failed.length) return t("status.failed", { n: transfers.failed.length }, transfers.failed.length);
  return t("status.noTransfers");
});
const phase = computed(() => sync.status?.phase.state ?? "off");
</script>
<template>
  <footer class="flex min-h-[26px] items-center gap-0.5 border-t border-line bg-panel px-1 text-xs text-muted" :class="compact && 'flex-wrap py-1'" :aria-label="$t('status.label')">
    <span v-if="info?.env === 'production'" class="mr-1 h-full bg-prod-mark px-2.5 font-semibold leading-[25px] text-[#1f1300]">{{ $t("env.production") }}</span>
    <span v-if="connection" class="flex min-w-0 items-center gap-1.5 px-2" role="status">
      <StateDot :state="connection.state" hide-label />
      <span class="truncate text-text">{{ connection.name }}</span>
      <span class="shrink-0">{{ $t(`conn.${connection.state}`) }}<template v-if="connection.latency !== null && connection.state === 'connected'"> · <span class="tabular-nums">{{ connection.latency }} ms</span></template></span>
    </span>
    <span v-else class="px-2">{{ $t("status.online", { n: online }, online) }}</span>
    <span class="flex-1" />
    <button v-if="updates.pending" type="button" class="status-btn text-accent" @click="updates.show"><CircleArrowUp :size="13" aria-hidden="true" />{{ $t("status.update", { version: updates.version }) }}</button>
    <button type="button" class="status-btn" @click="tabs.openSingleton('tunnels')">
      <Network :size="13" aria-hidden="true" />{{ $t("status.tunnels", { n: forwards.active.length }, forwards.active.length) }}
      <TriangleAlert v-if="forwards.active.some((f) => f.error)" :size="13" class="text-danger" :aria-label="$t('status.tunnelError')" />
    </button>
    <button type="button" class="status-btn" :aria-expanded="ui.dockOpen" @click="ui.dockOpen = !ui.dockOpen">
      <TriangleAlert v-if="transfers.conflicts.length || (!transfers.live.length && transfers.failed.length)" :size="13" class="text-danger" aria-hidden="true" />
      <ArrowDownUp v-else :size="13" aria-hidden="true" /><span class="tabular-nums">{{ transferText }}</span>
    </button>
    <button type="button" class="status-btn" @click="tabs.openSingleton('sync')">
      <TriangleAlert v-if="phase === 'failed'" :size="13" class="text-danger" aria-hidden="true" />
      <RefreshCw v-else :size="13" :class="phase === 'syncing' && 'spinner'" aria-hidden="true" />{{ $t(`sync.phase.${phase}`) }}<template v-if="phase === 'idle' && sync.status?.pendingOps"> · {{ $t("status.pending", { n: sync.status.pendingOps }, sync.status.pendingOps) }}</template>
    </button>
    <button v-tip="$t('actions.lock')" type="button" class="status-btn" :aria-label="$t('actions.lock')" @click="vault.lock"><Lock :size="13" aria-hidden="true" /></button>
  </footer>
</template>
<style scoped>
.status-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 22px;
  padding: 0 8px;
  border-radius: 3px;
  white-space: nowrap;
}
:global([data-touch] .status-btn) {
  height: 36px;
}
.status-btn:hover {
  background: var(--hover);
  color: var(--text);
}
.status-btn:focus-visible {
  outline-offset: -2px;
}
</style>
