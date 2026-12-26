<script setup lang="ts">
import { ChevronDown, Menu, Plus, Search } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { findLeaf, leaves } from "@/lib/layout";
import { newTabItems } from "@/lib/new-tab";
import { paneInfo } from "@/lib/pane-info";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import IconButton from "./ui/IconButton.vue";
import type { MenuItem } from "./ui/types";
import UiMenu from "./ui/UiMenu.vue";

/** Instead of the tabs and of the rail, where there is only room for one thing. */
const tabs = useTabs();
const ui = useUi();
const { t } = useI18n();
const infoOf = (tab: (typeof tabs.tabs)[number]) => {
  const shown = findLeaf(tab.root, tab.activeLeaf) ?? leaves(tab.root)[0];
  return paneInfo(shown.pane, shown.id);
};
const active = computed(() => infoOf(tabs.active));
const items = computed<MenuItem[]>(() => [
  ...tabs.tabs.map((tab) => {
    const info = infoOf(tab);
    return { label: [info.title, info.subtitle].filter(Boolean).join(" · "), icon: info.icon, checked: tab.id === tabs.activeId || undefined, run: () => tabs.activate(tab.id) };
  }),
  { separator: true },
  { label: t("actions.reopenTab"), disabled: !tabs.closed.length, run: () => tabs.reopen() },
  { label: t("tabs.closeOthers"), disabled: tabs.tabs.length < 2, run: () => void tabs.closeOthers(tabs.activeId) },
  { label: t("workspaces.title"), run: () => void ui.open("workspaces", {}) },
]);
</script>
<template>
  <header class="flex h-12 shrink-0 items-center gap-1 border-b border-line bg-panel px-1.5">
    <IconButton :icon="Menu" :size="19" :label="t('device.menu')" :aria-expanded="ui.drawer" @click="ui.drawer = !ui.drawer" />
    <UiMenu :items="items">
      <button type="button" class="flex h-10 min-w-0 flex-1 items-center gap-2 rounded-md px-2 text-left" :aria-label="`${t('device.tabs')}: ${active.title}`">
        <component :is="active.icon" :size="16" :stroke-width="1.75" class="shrink-0 text-muted" aria-hidden="true" />
        <span class="min-w-0 truncate font-semibold">{{ active.title }}</span>
        <span v-if="tabs.tabs.length > 1" class="shrink-0 rounded-sm bg-hover px-1.5 text-xs tabular-nums">{{ tabs.tabs.length }}</span>
        <ChevronDown :size="14" class="shrink-0 text-muted" aria-hidden="true" />
      </button>
    </UiMenu>
    <IconButton :icon="Search" :size="18" :label="t('actions.palette')" @click="ui.togglePalette()" />
    <UiMenu :items="newTabItems()" align="end"><IconButton :icon="Plus" :size="19" :label="t('tabs.new')" /></UiMenu>
  </header>
</template>
