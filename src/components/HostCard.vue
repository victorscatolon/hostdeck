<script setup lang="ts">
import { Database, Folder, MonitorUp, SquareTerminal, Star } from "@lucide/vue";
import { computed } from "vue";
import type { Host } from "@/ipc/bindings/Host";
import { hostMenu, newDbForHost, openDatabase, openFiles, openRemote, openTerminal, toggleFavorite } from "@/lib/actions";
import { tagColor } from "@/lib/defaults";
import { hostAddress, isSsh } from "@/lib/host";
import { FULL, measures, useHostSummary } from "@/lib/observe/summary";
import { remoteIcon } from "@/lib/remote";
import { useConnections } from "@/stores/connections";
import { useEntities } from "@/stores/entities";
import { usePrefs } from "@/stores/prefs";
import { DECK_TAB, useTabs } from "@/stores/tabs";
import BrandIcon from "./BrandIcon.vue";
import EnvBadge from "./EnvBadge.vue";
import StateDot from "./StateDot.vue";
import UiContextMenu from "./ui/UiContextMenu.vue";
import UiMenu from "./ui/UiMenu.vue";

const props = defineProps<{ host: Host }>();
const entities = useEntities();
const connections = useConnections();
const prefs = usePrefs();
const tabs = useTabs();
const dbs = computed(() => entities.dbsByHost.get(props.host.id) ?? []);
const state = computed(() => connections.stateOf(props.host.id));
const latency = computed(() => (state.value === "connected" ? (connections.byHost.get(props.host.id)?.latencyMs ?? null) : null));
const address = computed(() => hostAddress(props.host, entities.userOf(props.host)));
const ssh = computed(() => isSsh(props.host));
const summary = useHostSummary(() => props.host.id, () => prefs.value.deckMetrics && ssh.value && state.value === "connected", () => tabs.activeId === DECK_TAB);
const usage = computed(() => measures(summary.value));
const color = computed(() => tagColor(props.host.color));
// One database opens directly; several ask which one; none starts a new record.
const dbItems = computed(() => dbs.value.map((d) => ({ label: d.name, icon: Database, run: () => openDatabase(d.id) })));
const remotes = computed(() => entities.remotesByHost.get(props.host.id) ?? []);
const remoteItems = computed(() => remotes.value.map((r) => ({ label: r.name, icon: remoteIcon(r), run: () => openRemote(r) })));
</script>
<template>
  <UiContextMenu :items="hostMenu(host)">
    <article class="group/card flex flex-col overflow-hidden rounded-md border border-line bg-raised hover:border-edge" :aria-label="host.name">
      <div v-if="host.environment === 'production'" class="prod-strip" />
      <div class="flex-1 px-3 pb-2" :class="host.environment === 'production' ? 'pt-[7px]' : 'pt-[11px]'">
        <div class="flex items-center gap-2.5">
          <BrandIcon :os="host.os" :size="32" />
          <div class="min-w-0 flex-1">
            <div class="flex items-center gap-2">
              <StateDot :state="state" />
              <h3 class="min-w-0 truncate text-base font-semibold" :title="host.name">{{ host.name }}</h3>
              <span v-if="color" class="size-2 shrink-0 rounded-[2px]" :style="{ background: color }" />
              <span class="flex-1" />
              <button type="button" class="icon-btn -my-1 -mr-1.5 size-6! focus-visible:opacity-100 group-hover/card:opacity-100" :class="host.favorite ? 'text-accent' : 'opacity-0'" :aria-label="$t(host.favorite ? 'common.unfavorite' : 'common.favorite')" @click="toggleFavorite('host', host)">
                <Star :size="13" :fill="host.favorite ? 'currentColor' : 'none'" aria-hidden="true" />
              </button>
              <EnvBadge :env="host.environment" />
            </div>
            <p class="mt-0.5 truncate font-mono text-xs text-muted" :title="address">{{ address }}</p>
          </div>
        </div>
        <p class="mt-1.5 h-4 truncate text-xs text-faint">
          <span v-if="latency !== null" class="tabular-nums text-muted">{{ latency }} ms{{ host.tags.length ? " · " : "" }}</span>{{ host.tags.join(", ") }}
        </p>
        <dl v-if="usage.length" class="mt-1.5 grid grid-cols-3 gap-3 text-2xs" :aria-label="$t('observe.explore.summary.label', { name: host.name })">
          <div v-for="m in usage" :key="m.key" class="min-w-0">
            <div class="flex items-baseline justify-between gap-1">
              <dt class="truncate text-muted">{{ $t(`observe.explore.summary.${m.key}`) }}</dt>
              <dd class="tabular-nums" :class="m.value >= FULL ? 'font-semibold text-danger' : 'text-text'">{{ m.value }}%</dd>
            </div>
            <div class="mt-0.5 h-[3px] overflow-hidden rounded-[2px] bg-hover" aria-hidden="true"><div class="h-full rounded-[2px]" :class="m.value >= FULL ? 'bg-danger' : 'bg-edge'" :style="{ width: `${m.value}%` }" /></div>
          </div>
        </dl>
      </div>
      <div class="grid divide-x divide-line border-t border-line" :class="!ssh ? 'grid-cols-1' : remotes.length ? 'grid-cols-[1fr_1fr_1fr_34px]' : 'grid-cols-3'">
        <button v-if="ssh" type="button" class="act" :aria-label="$t('host.terminalOf', { name: host.name })" @click="openTerminal(host.id)"><SquareTerminal :size="14" :stroke-width="1.75" aria-hidden="true" />{{ $t("deck.terminal") }}</button>
        <button type="button" class="act" :aria-label="$t('host.filesOf', { name: host.name })" @click="openFiles(host.id)"><Folder :size="14" :stroke-width="1.75" aria-hidden="true" />{{ $t("deck.files") }}</button>
        <UiMenu v-if="dbs.length > 1" :items="dbItems" align="end">
          <button type="button" class="act" :aria-label="$t('host.databaseOf', { name: host.name })"><Database :size="14" :stroke-width="1.75" aria-hidden="true" />{{ $t("deck.database") }}</button>
        </UiMenu>
        <button v-else-if="ssh || dbs.length" type="button" class="act" :class="!dbs.length && 'text-faint!'" :aria-label="$t(dbs.length ? 'host.databaseOf' : 'host.addDatabaseTo', { name: host.name })" :title="dbs[0]?.name ?? $t('host.addDatabase')" @click="dbs[0] ? openDatabase(dbs[0].id) : newDbForHost(host)">
          <Database :size="14" :stroke-width="1.75" aria-hidden="true" />{{ $t(dbs.length ? "deck.database" : "deck.addDatabase") }}
        </button>
        <UiMenu v-if="remotes.length > 1" :items="remoteItems" align="end">
          <button type="button" class="act" :aria-label="$t('remote.host.open', { name: host.name })" :title="$t('remote.title')"><MonitorUp :size="14" :stroke-width="1.75" aria-hidden="true" /></button>
        </UiMenu>
        <button v-else-if="remotes.length" type="button" class="act" :aria-label="$t('remote.host.open', { name: host.name })" :title="remotes[0].name" @click="openRemote(remotes[0])"><component :is="remoteIcon(remotes[0])" :size="14" :stroke-width="1.75" aria-hidden="true" /></button>
      </div>
    </article>
  </UiContextMenu>
</template>
<style scoped>
.act {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  height: 30px;
  min-width: 0;
  font-size: 12px;
  color: var(--muted);
}
.act:hover,
.act[data-state="open"] {
  background: var(--accent-soft);
  color: var(--text);
}
.act:focus-visible {
  outline-offset: -2px;
}
</style>
