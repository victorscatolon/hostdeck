<script setup lang="ts">
import { NotebookText, PanelLeft, Search } from "@lucide/vue";
import { computed } from "vue";
import { displayCombo } from "@/lib/combo";
import { leaves } from "@/lib/layout";
import { NAV_GROUPS, NAV_SYSTEM, pageAvailable } from "@/lib/nav";
import { ICONS } from "@/lib/pane-info";
import { compact } from "@/lib/platform";
import { useBoardNews } from "@/stores/board-news";
import { useForge } from "@/stores/forge";
import { useKeymap } from "@/stores/keymap";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import IconButton from "./ui/IconButton.vue";
const tabs = useTabs();
const ui = useUi();
const keymap = useKeymap();
const forge = useForge();
const boardNews = useBoardNews();
/** What waits for the user in a page. */
const waiting = (kind: string) => (kind === "git" ? forge.count : kind === "boards" ? boardNews.unread : 0);
const current = computed(() => leaves(tabs.active.root).map((l) => l.pane.kind));
const notesOpen = computed(() => ui.sidebarMode === "notes" && ui.sidebarOpen);
</script>
<template>
  <nav class="flex flex-col items-center gap-1 overflow-y-auto border-r border-line bg-panel py-2 [scrollbar-width:none]" :aria-label="$t('nav.label')">
    <IconButton v-if="!compact" class="size-8! touch:size-10!" side="right" :icon="PanelLeft" :size="17" :label="$t('actions.toggleSidebar')" :combo="displayCombo(keymap.combos.toggleSidebar)" :aria-expanded="ui.sidebarOpen" @click="ui.toggleSidebar" />
    <IconButton class="size-8! touch:size-10!" side="right" :icon="Search" :size="17" :label="$t('actions.palette')" :combo="displayCombo(keymap.combos.palette)" @click="ui.togglePalette()" />
    <template v-for="(group, i) in NAV_GROUPS" :key="i">
      <div class="my-1 h-px w-5 shrink-0 bg-line" />
      <template v-for="kind in group.filter(pageAvailable)" :key="kind">
        <IconButton v-if="kind === 'notes'" class="size-8! touch:size-10!" side="right" :icon="NotebookText" :size="17" :label="$t('notes.shell.title')" :on="notesOpen" :aria-pressed="notesOpen" @click="ui.showSidebar(notesOpen ? 'hosts' : 'notes')" />
        <span v-else class="relative">
          <IconButton class="size-8! touch:size-10!" side="right" :icon="ICONS[kind]" :size="17" :label="!waiting(kind) ? $t(`nav.${kind}`) : $t(kind === 'git' ? 'forge.navCount' : 'boards.news.navCount', { n: waiting(kind) })" :on="current.includes(kind)" :aria-current="current.includes(kind) ? 'page' : undefined" @click="tabs.openSingleton(kind)" />
          <span v-if="waiting(kind)" class="pointer-events-none absolute -right-0.5 -top-0.5 min-w-4 rounded-full bg-accent px-1 text-center text-2xs font-semibold tabular-nums text-on-accent" aria-hidden="true">{{ waiting(kind) > 99 ? "99+" : waiting(kind) }}</span>
        </span>
      </template>
    </template>
    <div class="flex-1" />
    <IconButton v-for="kind in NAV_SYSTEM.filter(pageAvailable)" :key="kind" class="size-8! touch:size-10!" side="right" :icon="ICONS[kind]" :size="17" :label="$t(`nav.${kind}`)" :combo="kind === 'settings' ? displayCombo(keymap.combos.openSettings) : undefined" :on="current.includes(kind)" :aria-current="current.includes(kind) ? 'page' : undefined" @click="tabs.openSingleton(kind)" />
  </nav>
</template>
