<script setup lang="ts">
import { Database, FileInput, Plus, Server, Star } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import EnvBadge from "@/components/EnvBadge.vue";
import HostCard from "@/components/HostCard.vue";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import type { Host } from "@/ipc/bindings/Host";
import { databaseMenu, openDatabase } from "@/lib/actions";
import { newDb, newHost, tagColor } from "@/lib/defaults";
import { dbAddress } from "@/lib/pane-info";
import { buildForest, flatten } from "@/lib/tree";
import { useEntities } from "@/stores/entities";
import { useFilter } from "@/stores/filter";
import { useUi } from "@/stores/ui";

const entities = useEntities();
const filter = useFilter();
const ui = useUi();
const { t } = useI18n();

const sections = computed<{ key: string; path: string[]; color: string | null; hosts: Host[] }[]>(() => {
  const forest = buildForest(entities.lists.group, filter.hosts);
  // Favourites first within each group, without duplicating cards.
  const sort = (h: Host[]) => [...h].sort((a, b) => Number(b.favorite) - Number(a.favorite));
  const groups = flatten(forest.roots)
    .filter((n) => n.items.length)
    .map((n) => ({ key: n.group.id, path: n.path, color: tagColor(n.group.color), hosts: sort(n.items) }));
  return forest.loose.length ? [...groups, { key: "", path: [], color: null, hosts: sort(forest.loose) }] : groups;
});
/** Databases linked to a host already appear on its card. */
const direct = computed(() => filter.databases.filter((d) => !d.hostId || !entities.hostById.has(d.hostId)));
/** Only tags that filter something here; those of snippets stay on their own screen. */
const tags = computed(() => [...new Set([...entities.lists.host, ...entities.lists.dbConnection].flatMap((x) => x.tags))].sort((a, b) => a.localeCompare(b)));
const empty = computed(() => entities.loaded && !entities.lists.host.length && !entities.lists.dbConnection.length);
const importItems = computed(() => [
  { label: t("sshImport.title"), run: () => ui.open("sshImport", {}) },
  ...(["winscp", "dbeaver"] as const).map((source) => ({ label: t("import.title", { name: t(`import.${source}.name`) }), run: () => ui.open("import", { source }) })),
]);
</script>
<template>
  <div class="h-full overflow-y-auto">
    <UiEmpty v-if="empty" class="pt-24" :icon="Server" :title="t('deck.emptyTitle')" :body="t('deck.emptyBody')">
      <button type="button" class="btn btn-primary" @click="ui.open('host', { value: newHost() })"><Plus :size="14" aria-hidden="true" />{{ t("host.new") }}</button>
      <UiMenu :items="importItems"><button type="button" class="btn"><FileInput :size="14" aria-hidden="true" />{{ t("import.action") }}</button></UiMenu>
      <button type="button" class="btn" @click="ui.open('database', { value: newDb() })"><Database :size="14" aria-hidden="true" />{{ t("db.new") }}</button>
    </UiEmpty>
    <div v-else class="px-5 pb-10 pt-4">
      <div class="mb-4 flex flex-wrap items-center gap-1.5">
        <button type="button" class="chip" :aria-pressed="filter.favorites" @click="filter.favorites = !filter.favorites"><Star :size="12" aria-hidden="true" />{{ t("deck.favorites") }}</button>
        <button v-for="tag in tags" :key="tag" type="button" class="chip" :aria-pressed="filter.tags.includes(tag)" @click="filter.toggleTag(tag)">{{ tag }}</button>
        <button v-if="filter.active" type="button" class="btn btn-quiet h-6! text-xs text-accent" @click="filter.clear">{{ t("deck.clearFilters") }}</button>
        <span class="flex-1" />
        <button type="button" class="btn btn-primary" @click="ui.open('host', { value: newHost() })"><Plus :size="14" aria-hidden="true" />{{ t("host.new") }}</button>
      </div>

      <UiEmpty v-if="!sections.length && !direct.length" :title="t('deck.noMatch')" :body="t('deck.noMatchBody')">
        <button type="button" class="btn" @click="filter.clear">{{ t("deck.clearFilters") }}</button>
      </UiEmpty>

      <section v-for="s in sections" :key="s.key" class="mb-6">
        <h2 class="mb-2 flex items-center gap-1.5 font-semibold">
          <span v-if="s.color" class="size-2 rounded-[2px]" :style="{ background: s.color }" />
          <template v-if="s.path.length"><template v-for="(p, i) in s.path" :key="i"><span v-if="i" class="font-normal text-faint">/</span><span :class="i < s.path.length - 1 && 'font-normal text-muted'">{{ p }}</span></template></template>
          <template v-else>{{ t(sections.length > 1 ? "deck.ungrouped" : "sidebar.hosts") }}</template>
          <span class="font-normal tabular-nums text-faint">{{ s.hosts.length }}</span>
        </h2>
        <div class="grid grid-cols-[repeat(auto-fill,minmax(252px,1fr))] gap-3">
          <HostCard v-for="h in s.hosts" :key="h.id" :host="h" />
        </div>
      </section>

      <section v-if="direct.length">
        <h2 class="mb-2 font-semibold">{{ t("deck.directDatabases") }} <span class="font-normal tabular-nums text-faint">{{ direct.length }}</span></h2>
        <div class="grid grid-cols-[repeat(auto-fill,minmax(252px,1fr))] gap-3">
          <UiContextMenu v-for="d in direct" :key="d.id" :items="databaseMenu(d)">
            <button type="button" class="overflow-hidden rounded-md border border-line bg-raised text-left hover:border-edge hover:bg-hover" @click="openDatabase(d.id)">
              <div v-if="d.environment === 'production'" class="prod-strip" />
              <span class="flex items-center gap-2 px-3 pt-2.5">
                <Database :size="14" class="shrink-0" :style="{ color: tagColor(d.color) ?? 'var(--faint)' }" aria-hidden="true" />
                <span class="min-w-0 flex-1 truncate text-base font-semibold">{{ d.name }}</span>
                <EnvBadge :env="d.environment" />
              </span>
              <span class="block truncate px-3 pb-2.5 pl-[34px] pt-0.5 font-mono text-xs text-muted">{{ t(`db.driver.${d.driver}`) }} · {{ dbAddress(d.driver === "sqlite" ? (d.filePath ?? "") : `${d.address}:${d.port}`) }}</span>
            </button>
          </UiContextMenu>
        </div>
      </section>
    </div>
  </div>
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
