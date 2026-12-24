<script setup lang="ts">
import { Pencil, Play, Plus, ScrollText, SquareTerminal, Trash2 } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import ViewPage from "@/components/ViewPage.vue";
import type { Snippet } from "@/ipc/bindings/Snippet";
import { newSnippet } from "@/lib/defaults";
import { score } from "@/lib/fuzzy";
import { leaves } from "@/lib/layout";
import { paneInfo } from "@/lib/pane-info";
import { fillSnippet, snippetVars } from "@/lib/snippet";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import UiMenu from "@/components/ui/UiMenu.vue";
const { t } = useI18n();
const entities = useEntities();
const tabs = useTabs();
const ui = useUi();
const search = ref("");
const list = computed(() => entities.lists.snippet.filter((s) => !search.value.trim() || score(search.value, [s.name, s.description, ...s.tags].join(" ")) > 0));
const terminals = computed(() => tabs.tabs.flatMap((x) => leaves(x.root)).filter((l) => l.pane.kind === "terminal"));
/** Pastes into the chosen terminal without running: the paste goes through the same multi-line warning. */
async function insert(s: Snippet, leafId: string) {
  const values: Record<string, string> = {};
  for (const v of snippetVars(s.body)) {
    const value = await ui.prompt({ title: s.name, label: v.name, value: v.initial, confirmLabel: t("common.continue") });
    if (value === null) return;
    values[v.name] = value;
  }
  tabs.focusLeaf(leafId);
  tabs.hooks.get(leafId)?.insert?.(fillSnippet(s.body, values).replace(/\n+$/, ""));
}
const insertItems = (s: Snippet) => terminals.value.map((l) => ({ label: paneInfo(l.pane).title, icon: SquareTerminal, run: () => void insert(s, l.id) }));
async function remove(s: Snippet) {
  if (await ui.confirm({ title: t("snippet.deleteTitle", { name: s.name }), body: t("common.cannotUndo"), confirmLabel: t("common.delete"), danger: true })) await entities.remove("snippet", s.id);
}
</script>
<template>
  <ViewPage :title="t('nav.snippets')" :body="t('snippet.pageBody')">
    <template #actions><button type="button" class="btn btn-primary" @click="ui.open('snippet', { value: newSnippet() })"><Plus :size="14" aria-hidden="true" />{{ t("snippet.new") }}</button></template>
    <UiEmpty v-if="!entities.lists.snippet.length" class="mx-0! px-0!" :icon="ScrollText" :title="t('snippet.empty')" :body="t('snippet.emptyBody')" />
    <template v-else>
      <input v-model="search" type="text" class="field mb-3 max-w-72" :placeholder="t('snippet.search')" :aria-label="t('snippet.search')" />
      <ul class="border-t border-line">
        <li v-for="s in list" :key="s.id" class="flex items-start gap-4 border-b border-line py-3">
          <div class="min-w-0 flex-1">
            <p class="font-semibold">{{ s.name }}<span v-if="s.tags.length" class="ml-2 text-xs font-normal text-faint">{{ s.tags.join(", ") }}</span></p>
            <p v-if="s.description" class="text-muted">{{ s.description }}</p>
            <pre class="mt-1.5 max-h-24 overflow-hidden whitespace-pre-wrap rounded-sm bg-panel px-2 py-1 font-mono text-xs [overflow-wrap:anywhere]">{{ s.body }}</pre>
          </div>
          <div class="flex items-center gap-0.5">
            <UiMenu v-if="terminals.length" :items="insertItems(s)" align="end"><button type="button" class="btn btn-quiet">{{ t("snippet.insert") }}</button></UiMenu>
            <button type="button" class="btn mr-1" @click="ui.open('runSnippet', { snippet: s, hostIds: [] })"><Play :size="13" aria-hidden="true" />{{ t("snippet.run") }}</button>
            <IconButton :icon="Pencil" :size="14" :label="t('common.edit')" @click="ui.open('snippet', { value: s })" />
            <IconButton :icon="Trash2" :size="14" :label="t('common.delete')" @click="remove(s)" />
          </div>
        </li>
      </ul>
      <p v-if="!list.length" class="py-4 text-muted">{{ t("sidebar.nothing") }}</p>
    </template>
  </ViewPage>
</template>
