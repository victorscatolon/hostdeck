<script setup lang="ts">
import { Database, FileInput, MonitorUp, Plus, Server, Star } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import BrandIcon from "@/components/BrandIcon.vue";
import EnvBadge from "@/components/EnvBadge.vue";
import HostCard from "@/components/HostCard.vue";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import ViewPage from "@/components/ViewPage.vue";
import type { GroupScope } from "@/ipc/bindings/GroupScope";
import { databaseMenu, openDatabase, openRemote, remoteMenu } from "@/lib/actions";
import { newDb, newHost, tagColor } from "@/lib/defaults";
import { dbAddress } from "@/lib/pane-info";
import { remoteAddress, remoteIcon } from "@/lib/remote";
import { buildForest, flatten, scopedGroups } from "@/lib/tree";
import { useEntities } from "@/stores/entities";
import { useFilter } from "@/stores/filter";
import { useUi } from "@/stores/ui";

const entities = useEntities();
const filter = useFilter();
const ui = useUi();
const { t } = useI18n();

function sectionsOf<T extends { groupId: string | null; favorite: boolean }>(scope: GroupScope, all: T[]): { key: string; path: string[]; color: string | null; items: T[] }[] {
  const forest = buildForest(scopedGroups(entities.lists.group, scope), all);
  // Favourites first within each group, without duplicating cards.
  const sort = (h: T[]) => [...h].sort((a, b) => Number(b.favorite) - Number(a.favorite));
  const groups = flatten(forest.roots)
    .filter((n) => n.items.length)
    .map((n) => ({ key: n.group.id, path: n.path, color: tagColor(n.group.color), items: sort(n.items) }));
  return forest.loose.length ? [...groups, { key: "", path: [], color: null, items: sort(forest.loose) }] : groups;
}
const sections = computed(() => sectionsOf("host", filter.hosts));
/** What is linked to a host already appears on its card; what was put in a group appears there too. */
function apart(scope: GroupScope) {
  const groups = new Set(scopedGroups(entities.lists.group, scope).map((g) => g.id));
  return ({ hostId, groupId }: { hostId: string | null; groupId: string | null }) => !hostId || !entities.hostById.has(hostId) || (!!groupId && groups.has(groupId));
}
const direct = computed(() => filter.databases.filter(apart("database")));
const dbSections = computed(() => sectionsOf("database", direct.value));
const remotes = computed(() => {
  const shown = apart("remote");
  return filter.remotes.filter((r) => shown(r.value));
});
const remoteSections = computed(() => sectionsOf("remote", remotes.value));
/** Only tags that filter something here; those of snippets stay on their own screen. */
const tags = computed(() => [...new Set([...entities.lists.host, ...entities.lists.dbConnection, ...entities.lists.remoteDesktop, ...entities.lists.terminalConnection].flatMap((x) => x.tags))].sort((a, b) => a.localeCompare(b)));
const empty = computed(() => entities.loaded && !entities.lists.host.length && !entities.lists.dbConnection.length && !entities.lists.remoteDesktop.length && !entities.lists.terminalConnection.length);
</script>
<template>
  <ViewPage :title="t('nav.deck')" :empty="empty">
    <template #empty>
      <UiEmpty fill :icon="Server" :title="t('deck.emptyTitle')" :body="t('deck.emptyBody')">
        <button type="button" class="btn btn-primary" @click="ui.open('host', { value: newHost() })"><Plus :size="14" aria-hidden="true" />{{ t("host.new") }}</button>
        <button type="button" class="btn" @click="ui.open('database', { value: newDb() })"><Database :size="14" aria-hidden="true" />{{ t("db.new") }}</button>
        <button type="button" class="btn" @click="ui.open('import', { areas: ['hosts', 'databases'] })"><FileInput :size="14" aria-hidden="true" />{{ t("import.action") }}</button>
      </UiEmpty>
    </template>
    <template #start>
      <div class="flex min-w-60 flex-1 flex-wrap items-center gap-1.5">
        <button type="button" class="chip" :aria-pressed="filter.favorites" @click="filter.favorites = !filter.favorites"><Star :size="12" aria-hidden="true" />{{ t("deck.favorites") }}</button>
        <button v-for="tag in tags" :key="tag" type="button" class="chip" :aria-pressed="filter.tags.includes(tag)" @click="filter.toggleTag(tag)">{{ tag }}</button>
        <button v-if="filter.active" type="button" class="btn btn-quiet h-6! text-xs text-accent" @click="filter.clear">{{ t("deck.clearFilters") }}</button>
      </div>
    </template>
    <template #actions>
      <button type="button" class="btn" @click="ui.open('import', { areas: ['hosts', 'databases'] })"><FileInput :size="14" aria-hidden="true" />{{ t("import.action") }}</button>
      <button type="button" class="btn btn-primary" @click="ui.open('host', { value: newHost() })"><Plus :size="14" aria-hidden="true" />{{ t("host.new") }}</button>
    </template>
    <UiEmpty v-if="!sections.length && !direct.length && !remotes.length" :title="t('deck.noMatch')" :body="t('deck.noMatchBody')">
      <button type="button" class="btn" @click="filter.clear">{{ t("deck.clearFilters") }}</button>
    </UiEmpty>

    <section v-for="s in sections" :key="s.key" class="mb-6">
      <h2 class="mb-2 flex items-center gap-1.5 font-semibold">
        <span v-if="s.color" class="size-2 rounded-[2px]" :style="{ background: s.color }" />
        <template v-if="s.path.length"><template v-for="(p, i) in s.path" :key="i"><span v-if="i" class="font-normal text-faint">/</span><span :class="i < s.path.length - 1 && 'font-normal text-muted'">{{ p }}</span></template></template>
        <template v-else>{{ t(sections.length > 1 ? "deck.ungrouped" : "sidebar.hosts") }}</template>
        <span class="font-normal tabular-nums text-faint">{{ s.items.length }}</span>
      </h2>
      <div class="grid grid-cols-[repeat(auto-fill,minmax(252px,1fr))] gap-3">
        <HostCard v-for="h in s.items" :key="h.id" :host="h" />
      </div>
    </section>

    <section v-for="s in dbSections" :key="`db:${s.key}`" class="mb-6">
      <h2 class="mb-2 flex items-center gap-1.5 font-semibold">
        <Database v-if="s.path.length" :size="13" class="shrink-0" :style="{ color: s.color ?? 'var(--faint)' }" aria-hidden="true" />
        <template v-if="s.path.length"><template v-for="(p, i) in s.path" :key="i"><span v-if="i" class="font-normal text-faint">/</span><span :class="i < s.path.length - 1 && 'font-normal text-muted'">{{ p }}</span></template></template>
        <template v-else>{{ t("deck.directDatabases") }}</template>
        <span class="font-normal tabular-nums text-faint">{{ s.items.length }}</span>
      </h2>
      <div class="grid grid-cols-[repeat(auto-fill,minmax(252px,1fr))] gap-3">
        <UiContextMenu v-for="d in s.items" :key="d.id" :items="databaseMenu(d)">
          <button type="button" class="overflow-hidden rounded-md border border-line bg-raised text-left hover:border-edge hover:bg-hover" @click="openDatabase(d.id)">
            <div v-if="entities.dbEnv(d.id) === 'production'" class="prod-strip" />
            <span class="flex items-center gap-2.5 px-3 py-2.5">
              <BrandIcon :driver="d.driver" :size="32" />
              <span class="min-w-0 flex-1">
                <span class="flex items-center gap-2">
                  <span class="min-w-0 truncate text-base font-semibold">{{ d.name }}</span>
                  <span v-if="tagColor(d.color)" class="size-2 shrink-0 rounded-[2px]" :style="{ background: tagColor(d.color)! }" />
                  <span class="flex-1" />
                  <EnvBadge :env="entities.dbEnv(d.id)" />
                </span>
                <span class="mt-0.5 block truncate font-mono text-xs text-muted">{{ dbAddress(d.driver === "sqlite" ? (d.filePath ?? "") : `${d.address}:${d.port}`, d.hostId ? entities.hostById.get(d.hostId)?.name : undefined) }}</span>
              </span>
            </span>
          </button>
        </UiContextMenu>
      </div>
    </section>

    <section v-for="s in remoteSections" :key="`remote:${s.key}`" class="mb-6">
      <h2 class="mb-2 flex items-center gap-1.5 font-semibold">
        <MonitorUp v-if="s.path.length" :size="13" class="shrink-0" :style="{ color: s.color ?? 'var(--faint)' }" aria-hidden="true" />
        <template v-if="s.path.length"><template v-for="(p, i) in s.path" :key="i"><span v-if="i" class="font-normal text-faint">/</span><span :class="i < s.path.length - 1 && 'font-normal text-muted'">{{ p }}</span></template></template>
        <template v-else>{{ t("remote.direct") }}</template>
        <span class="font-normal tabular-nums text-faint">{{ s.items.length }}</span>
      </h2>
      <div class="grid grid-cols-[repeat(auto-fill,minmax(252px,1fr))] gap-3">
        <UiContextMenu v-for="r in s.items" :key="r.id" :items="remoteMenu(r)">
          <button type="button" class="overflow-hidden rounded-md border border-line bg-raised text-left hover:border-edge hover:bg-hover" @click="openRemote(r)">
            <div v-if="entities.envThrough(r.value) === 'production'" class="prod-strip" />
            <span class="flex items-center gap-2.5 px-3 py-2.5">
              <span class="grid size-8 shrink-0 place-items-center rounded-md bg-hover text-muted"><component :is="remoteIcon(r)" :size="18" :stroke-width="1.75" aria-hidden="true" /></span>
              <span class="min-w-0 flex-1">
                <span class="flex items-center gap-2">
                  <span class="min-w-0 truncate text-base font-semibold">{{ r.name }}</span>
                  <span v-if="tagColor(r.value.color)" class="size-2 shrink-0 rounded-[2px]" :style="{ background: tagColor(r.value.color)! }" />
                  <span class="flex-1" />
                  <EnvBadge :env="entities.envThrough(r.value)" />
                </span>
                <span class="mt-0.5 block truncate font-mono text-xs text-muted">{{ dbAddress(remoteAddress(r), r.value.hostId ? entities.hostById.get(r.value.hostId)?.name : undefined) }}</span>
              </span>
            </span>
          </button>
        </UiContextMenu>
      </div>
    </section>
  </ViewPage>
</template>
<style scoped>
.chip {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 24px;
  padding: 0 9px;
  border: 1px solid var(--line);
  border-radius: 5px;
  font-size: 12px;
  color: var(--muted);
}
.chip:hover {
  background: var(--hover);
}
.chip[aria-pressed="true"] {
  background: var(--accent-soft);
  border-color: var(--accent);
  color: var(--text);
}
</style>
