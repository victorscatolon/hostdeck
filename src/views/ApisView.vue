<script setup lang="ts">
import { Braces, ChevronDown, Ellipsis, FileInput, FolderGit2, ListChecks, Plus, Star, TriangleAlert } from "@lucide/vue";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { isAndroid } from "@/lib/platform";
import EnvironmentsEditor from "@/components/api/environments/EnvironmentsEditor.vue";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import EnvBadge from "@/components/EnvBadge.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSearch from "@/components/ui/UiSearch.vue";
import ViewPage from "@/components/ViewPage.vue";
import type { ApiCollection } from "@/ipc/bindings/ApiCollection";
import { collectionMenu, environmentMenu, importApis, newCollection, openApi, openLinkedFolder, openRunner } from "@/lib/api/collections/actions";
import { tagColor } from "@/lib/defaults";
import { drag, registerPanel } from "@/lib/file-drag";
import { score } from "@/lib/fuzzy";
import { buildForest, flatten, scopedGroups } from "@/lib/tree";
import { useApi } from "@/stores/api";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
const props = defineProps<{ leafId: string; visible: boolean; active: boolean }>();
const { t } = useI18n();
const api = useApi();
const entities = useEntities();
const tabs = useTabs();
const part = ref<"collections" | "environments">("collections");
const parts = computed(() => (["collections", "environments"] as const).map((id) => ({ id, label: t(`api.shell.page.${id}`) })));

const search = ref("");
const found = computed(() => {
  const q = search.value.trim();
  return q ? api.collections.filter((c) => score(q, [c.name, c.description, c.link?.path, api.hostOf(c.id)?.name].join(" ")) > 0) : api.collections;
});
/** One title per group, with its path; without groups, no titles. */
const sections = computed(() => {
  const forest = buildForest(scopedGroups(entities.lists.group, "api"), found.value);
  const grouped = flatten(forest.roots).filter((n) => n.items.length).map((n) => ({ id: n.group.id, label: n.path.join(" / "), items: n.items }));
  return [...grouped, ...(forest.loose.length ? [{ id: "", label: grouped.length ? t("api.shell.page.ungrouped") : "", items: forest.loose }] : [])];
});
const detail = (c: ApiCollection) => c.link?.path ?? c.description.split("\n", 1)[0];

const editor = ref<InstanceType<typeof EnvironmentsEditor> | null>(null);
async function show(next: "collections" | "environments") {
  if (next === "collections" && editor.value && !(await editor.value.canClose())) return;
  part.value = next;
}

const input = ref<InstanceType<typeof UiSearch> | null>(null);
const id = `apis-${crypto.randomUUID()}`;
const offs = [
  tabs.register(props.leafId, { focus: () => input.value?.focus(), find: () => input.value?.select(), canClose: () => editor.value?.canClose() ?? true }),
  registerPanel(id, {
    dir: () => (props.visible && part.value === "collections" ? { side: { type: "local" }, path: "" } : null),
    drop: (items) => {
      const paths = items.flatMap((i) => (i.ref.side.type === "local" ? [i.ref.path] : []));
      if (paths.length) importApis({ paths });
    },
  }),
];
onMounted(() => props.active && input.value?.focus());
onBeforeUnmount(() => offs.forEach((off) => off()));
</script>
<template>
  <ViewPage :title="t('nav.apis')" flush>
    <template #start>
      <SegmentedTabs :model-value="part" :items="parts" :label="t('api.shell.page.tabs')" @update:model-value="show" />
      <UiSearch v-if="part === 'collections' && api.collections.length" ref="input" v-model="search" :label="t('api.shell.page.search')" />
    </template>
    <template v-if="part === 'collections' && api.collections.length" #actions>
      <button v-if="!isAndroid" type="button" class="btn btn-quiet" @click="openLinkedFolder()"><FolderGit2 :size="14" aria-hidden="true" />{{ t("api.shell.link.open") }}</button>
      <button type="button" class="btn" @click="importApis()"><FileInput :size="14" aria-hidden="true" />{{ t("import.action") }}</button>
      <button type="button" class="btn btn-primary" @click="newCollection()"><Plus :size="14" aria-hidden="true" />{{ t("api.shell.collection.new") }}</button>
    </template>
    <EnvironmentsEditor v-if="part === 'environments'" ref="editor" class="min-h-0 flex-1" :collection-id="null" />
    <div v-else :data-drop-panel="id" class="min-h-0 flex-1 overflow-y-auto" :class="drag.overPanel === id && 'bg-accent-soft'">
      <UiEmpty v-if="api.loaded && !api.collections.length" fill :icon="Braces" :title="t('api.shell.page.empty')" :body="`${t('api.shell.page.emptyBody')} ${t('api.shell.page.dropHint')}`">
        <button type="button" class="btn btn-primary" @click="newCollection()"><Plus :size="14" aria-hidden="true" />{{ t("api.shell.collection.new") }}</button>
        <button type="button" class="btn" @click="importApis()"><FileInput :size="14" aria-hidden="true" />{{ t("import.action") }}</button>
        <button v-if="!isAndroid" type="button" class="btn" @click="openLinkedFolder()"><FolderGit2 :size="14" aria-hidden="true" />{{ t("api.shell.link.open") }}</button>
      </UiEmpty>
      <UiEmpty v-else-if="api.loaded && !found.length" small :title="t('api.shell.page.noMatch')" />
      <section v-for="s in sections" v-else :key="s.id" class="px-4 pb-2 pt-3">
        <h2 v-if="s.label" class="mb-1 truncate text-xs font-semibold text-muted">{{ s.label }}</h2>
        <ul>
          <li v-for="c in s.items" :key="c.id" class="border-b border-line last:border-0">
            <UiContextMenu :items="collectionMenu(c)">
              <div class="group flex min-h-11 items-center gap-2 rounded-sm px-2 hover:bg-hover">
                <Braces :size="15" class="shrink-0" :style="{ color: tagColor(c.color) ?? 'var(--faint)' }" aria-hidden="true" />
                <button type="button" class="min-w-0 flex-1 py-1 text-left focus-visible:-outline-offset-2" @click="openApi(c.id)">
                  <span class="flex min-w-0 items-center gap-1.5">
                    <span class="truncate font-medium">{{ c.name }}</span>
                    <Star v-if="c.favorite" :size="12" class="shrink-0 fill-current text-faint" role="img" :aria-label="t('deck.favorites')" />
                    <TriangleAlert v-if="c.link?.error" :size="13" class="shrink-0 text-danger" role="img" :aria-label="t('api.shell.link.missing')" />
                    <FolderGit2 v-else-if="c.link" :size="13" class="shrink-0 text-faint" role="img" :aria-label="t('api.shell.link.linked')" />
                    <EnvBadge :env="api.envOf(c.id)" />
                  </span>
                  <span v-if="detail(c)" class="block truncate text-xs text-muted" :class="c.link && 'font-mono'">{{ detail(c) }}</span>
                </button>
                <span v-if="api.hostOf(c.id)" class="hidden max-w-40 truncate text-xs text-muted @2xl:block">{{ t("api.shell.page.through", { name: api.hostOf(c.id)!.name }) }}</span>
                <UiMenu :items="environmentMenu(c.id)" align="end">
                  <button type="button" class="btn btn-quiet hidden max-w-44 px-2! @lg:flex" :disabled="!!c.link?.error" :aria-label="t('api.shell.page.environmentOf', { name: c.name })"><span class="truncate" :class="!api.activeEnvironment(c.id) && 'text-muted'">{{ api.activeEnvironment(c.id)?.name ?? t("api.shell.environment.none") }}</span><ChevronDown :size="13" class="shrink-0 text-faint" aria-hidden="true" /></button>
                </UiMenu>
                <IconButton :icon="ListChecks" :label="t('api.shell.page.runNamed', { name: c.name })" :disabled="!!c.link?.error" @click="openRunner(c.id)" />
                <UiMenu :items="collectionMenu(c)" align="end"><IconButton :icon="Ellipsis" :label="t('api.shell.page.moreFor', { name: c.name })" /></UiMenu>
              </div>
            </UiContextMenu>
          </li>
        </ul>
      </section>
    </div>
  </ViewPage>
</template>
