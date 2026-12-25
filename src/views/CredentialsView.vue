<script setup lang="ts">
import { FileInput, Folder, FolderPlus, Folders, KeySquare, Pencil, Plus, Search, Trash2 } from "@lucide/vue";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import CredentialRow from "@/components/credentials/CredentialRow.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { Credential } from "@/ipc/bindings/Credential";
import type { Group } from "@/ipc/bindings/Group";
import { deleteProject, findCredentials, localDay, projectPaths } from "@/lib/credentials";
import { newCredential, newGroup, tagColor } from "@/lib/defaults";
import { buildForest, flatten, scopedGroups, type GroupNode } from "@/lib/tree";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import { useVault } from "@/stores/vault";
const props = defineProps<{ leafId: string; visible: boolean; active: boolean }>();
const { t } = useI18n();
const entities = useEntities();
const tabs = useTabs();
const ui = useUi();
const vault = useVault();
/** The shell stays mounted while the vault is locked, so the revealed values depend on both. */
const shown = computed(() => props.visible && vault.ready);

// Projects. Ids are UUIDs, so they do not collide with these two.
const ALL = "all";
const LOOSE = "none";
const chosen = ref(ALL);
const all = computed(() => entities.lists.credential);
const forest = computed(() => buildForest(scopedGroups(entities.lists.group, "credential"), all.value));
const inside = (n: GroupNode<Credential>): Credential[] => [...n.items, ...n.children.flatMap(inside)];
const projects = computed(() => flatten(forest.value.roots).map((n) => ({ ...n, all: inside(n) })));
const paths = computed(() => projectPaths(entities.lists.group));
const project = computed(() => projects.value.find((p) => p.group.id === chosen.value));
/** A project deleted here or on another device gives way to the whole list. */
const selected = computed(() => (project.value || chosen.value === LOOSE ? chosen.value : ALL));
const places = computed(() => [
  { value: ALL, label: t("credential.all"), count: all.value.length, depth: 0, group: null },
  ...projects.value.map((p) => ({ value: p.group.id, label: p.group.name, count: p.all.length, depth: p.depth, group: p.group })),
  { value: LOOSE, label: t("project.none"), count: forest.value.loose.length, depth: 0, group: null },
]);
const options = computed(() => places.value.map((p) => ({ value: p.value, label: `${paths.value.get(p.value) ?? p.label} (${p.count})` })));
const projectMenu = (group: Group): MenuItem[] => [
  { label: t("project.newKey"), icon: KeySquare, run: () => ui.open("credential", { value: newCredential(group.id) }) },
  { label: t("project.newSub"), icon: FolderPlus, run: () => ui.open("group", { value: newGroup("credential", group.id) }) },
  { separator: true },
  { label: t("common.edit"), icon: Pencil, run: () => ui.open("group", { value: group }) },
  { label: t("common.delete"), icon: Trash2, danger: true, run: () => void deleteProject(group) },
];
const importItems = (["dotenv", "bitwarden", "onepassword"] as const).map((source): MenuItem => ({ label: t("import.title", { name: t(`import.${source}.name`) }), run: () => ui.open("import", { source }) }));
const create = () => ui.open("credential", { value: newCredential(project.value?.group.id) });
const createProject = () => ui.open("group", { value: newGroup("credential") });

// Search
const search = ref("");
const everywhere = ref(false);
const searching = computed(() => search.value.trim() !== "");
const scope = computed(() => (selected.value === ALL || (searching.value && everywhere.value) ? all.value : selected.value === LOOSE ? forest.value.loose : (project.value?.all ?? [])));
const list = computed(() => findCredentials(scope.value, search.value, paths.value));
/** What the search would find in the other projects, offered when there is nothing here. */
const elsewhere = computed(() => (searching.value && !list.value.length && scope.value !== all.value ? findCredentials(all.value, search.value, paths.value).length : 0));
/** The project of a row is only worth saying when it is not the selected one. */
const projectOf = (c: Credential) => (c.groupId === project.value?.group.id ? undefined : paths.value.get(c.groupId ?? ""));

// The expiry marks follow the day in a page left open.
const today = ref(localDay());
let clock: ReturnType<typeof setInterval> | undefined;
watch(shown, (on) => {
  clearInterval(clock);
  if (!on) return;
  today.value = localDay();
  clock = setInterval(() => (today.value = localDay()), 60_000);
}, { immediate: true });

const input = ref<HTMLInputElement | null>(null);
const focusSearch = () => input.value?.focus();
const off = tabs.register(props.leafId, { focus: focusSearch, find: () => input.value?.select() });
onMounted(() => props.active && focusSearch());
onBeforeUnmount(() => {
  off();
  clearInterval(clock);
});
</script>
<template>
  <div class="@container flex h-full flex-col">
    <h1 class="sr-only">{{ t("nav.credentials") }}</h1>
    <UiEmpty v-if="entities.loaded && !all.length && !projects.length" :icon="KeySquare" :title="t('credential.empty')" :body="t('credential.emptyBody')">
      <button type="button" class="btn btn-primary" @click="create"><Plus :size="14" aria-hidden="true" />{{ t("credential.new") }}</button>
      <button type="button" class="btn" @click="createProject"><FolderPlus :size="14" aria-hidden="true" />{{ t("project.new") }}</button>
      <UiMenu :items="importItems" align="end"><button type="button" class="btn"><FileInput :size="14" aria-hidden="true" />{{ t("import.action") }}</button></UiMenu>
    </UiEmpty>
    <template v-else>
      <div class="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-2 border-b border-line px-3 py-2">
        <div class="relative min-w-40 max-w-96 flex-1">
          <Search :size="13" class="pointer-events-none absolute left-2 top-[7.5px] text-faint" aria-hidden="true" />
          <input ref="input" v-model="search" type="text" class="field pl-7" :placeholder="t('credential.search')" :aria-label="t('credential.search')" @keydown.esc="search = ''" />
        </div>
        <UiCheck v-if="selected !== ALL && searching" :model-value="everywhere" :label="t('credential.everywhere')" @update:model-value="everywhere = $event === true" />
        <span class="hidden flex-1 @lg:block" />
        <UiMenu :items="importItems" align="end"><button type="button" class="btn"><FileInput :size="14" aria-hidden="true" />{{ t("import.action") }}</button></UiMenu>
        <button type="button" class="btn btn-primary" @click="create"><Plus :size="14" aria-hidden="true" />{{ t("credential.new") }}</button>
      </div>
      <div class="flex min-h-0 flex-1">
        <nav class="hidden w-56 shrink-0 flex-col border-r border-line bg-panel @2xl:flex" :aria-label="t('project.list')">
          <div class="flex h-9 shrink-0 items-center pl-3 pr-1.5">
            <h2 class="flex-1 text-xs font-semibold text-muted">{{ t("project.list") }}</h2>
            <IconButton :icon="FolderPlus" :size="14" :label="t('project.new')" @click="createProject" />
          </div>
          <ul class="min-h-0 flex-1 overflow-y-auto px-1.5 pb-3">
            <li v-for="p in places" :key="p.value">
              <UiContextMenu :items="p.group ? projectMenu(p.group) : []" :disabled="!p.group">
                <button
                  type="button"
                  class="flex h-7 w-full items-center gap-1.5 rounded-sm pr-2 text-left focus-visible:-outline-offset-2"
                  :class="p.value === selected ? 'bg-accent-soft font-medium' : 'hover:bg-hover'"
                  :style="{ paddingLeft: `${6 + p.depth * 14}px` }"
                  :aria-current="p.value === selected ? 'true' : undefined"
                  @click="chosen = p.value"
                >
                  <component :is="p.value === ALL ? Folders : Folder" :size="14" class="shrink-0" :stroke-dasharray="p.value === LOOSE ? '3 3' : undefined" :style="{ color: tagColor(p.group?.color ?? null) ?? 'var(--faint)' }" aria-hidden="true" />
                  <span class="min-w-0 flex-1 truncate" :title="p.label">{{ p.label }}</span>
                  <span class="text-xs font-normal tabular-nums text-faint">{{ p.count }}</span>
                </button>
              </UiContextMenu>
            </li>
          </ul>
        </nav>
        <div class="flex min-w-0 flex-1 flex-col">
          <div class="flex shrink-0 items-center gap-1 px-4 pb-1 pt-2.5" :class="!project && '@2xl:hidden'">
            <h2 class="hidden min-w-0 truncate font-semibold @2xl:block">{{ paths.get(selected) }}</h2>
            <UiSelect class="min-w-0 flex-1 @2xl:hidden" :model-value="selected" :options="options" :label="t('project.label')" @update:model-value="chosen = $event" />
            <span class="hidden flex-1 @2xl:block" />
            <IconButton v-if="!project" :icon="FolderPlus" :size="14" :label="t('project.new')" @click="createProject" />
            <template v-else>
              <IconButton :icon="FolderPlus" :size="14" :label="t('project.newSub')" @click="ui.open('group', { value: newGroup('credential', project.group.id) })" />
              <IconButton :icon="Pencil" :size="14" :label="t('project.edit')" @click="ui.open('group', { value: project.group })" />
              <IconButton :icon="Trash2" :size="14" :label="t('project.delete')" @click="deleteProject(project.group)" />
            </template>
          </div>
          <div class="min-h-0 flex-1 overflow-y-auto px-4 pb-8">
            <ul v-if="list.length" :aria-label="t('nav.credentials')">
              <CredentialRow v-for="c in list" :key="c.id" :credential="c" :project="projectOf(c)" :today="today" :shown="shown" />
            </ul>
            <UiEmpty v-else-if="searching" class="mx-0! px-0!" small :title="t('sidebar.nothing')">
              <button v-if="elsewhere" type="button" class="btn" @click="everywhere = true">{{ t("credential.elsewhere", { n: elsewhere }, elsewhere) }}</button>
            </UiEmpty>
            <UiEmpty v-else class="mx-0! px-0!" small :title="t('credential.noneHere')">
              <button type="button" class="btn" @click="create"><Plus :size="14" aria-hidden="true" />{{ t("credential.new") }}</button>
            </UiEmpty>
          </div>
        </div>
      </div>
    </template>
  </div>
</template>
