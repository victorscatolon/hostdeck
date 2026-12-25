<script setup lang="ts">
import { Braces, KeyRound, KeySquare, LayoutDashboard, LayoutGrid, Network, NotebookText, PanelLeft, RefreshCw, ScrollText, Search, Settings, SquareTerminal } from "@lucide/vue";
import { computed } from "vue";
import { displayCombo } from "@/lib/combo";
import { leaves, type SingletonKind } from "@/lib/layout";
import { useKeymap } from "@/stores/keymap";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import IconButton from "./ui/IconButton.vue";
const tabs = useTabs();
const ui = useUi();
const keymap = useKeymap();
const top: { kind: SingletonKind; icon: typeof Network }[] = [
  { kind: "deck", icon: LayoutGrid },
  { kind: "terminals", icon: SquareTerminal },
  { kind: "apis", icon: Braces },
  { kind: "tunnels", icon: Network },
  { kind: "snippets", icon: ScrollText },
  { kind: "dashboards", icon: LayoutDashboard },
  { kind: "credentials", icon: KeySquare },
  { kind: "identities", icon: KeyRound },
  { kind: "sync", icon: RefreshCw },
];
const current = computed(() => leaves(tabs.active.root).map((l) => l.pane.kind));
</script>
<template>
  <nav class="flex flex-col items-center gap-1 border-r border-line bg-panel py-2" :aria-label="$t('nav.label')">
    <IconButton class="size-8!" :icon="PanelLeft" :size="17" :label="$t('actions.toggleSidebar')" :combo="displayCombo(keymap.combos.toggleSidebar)" :aria-expanded="ui.sidebarOpen" @click="ui.toggleSidebar" />
    <IconButton class="size-8!" :icon="Search" :size="17" :label="$t('actions.palette')" :combo="displayCombo(keymap.combos.palette)" @click="ui.togglePalette()" />
    <div class="my-1 h-px w-5 bg-line" />
    <IconButton
      v-for="n in top"
      :key="n.kind"
      class="size-8!"
      :icon="n.icon"
      :size="17"
      :label="$t(`nav.${n.kind}`)"
      :on="current.includes(n.kind)"
      :aria-current="current.includes(n.kind) ? 'page' : undefined"
      @click="tabs.openSingleton(n.kind)"
    />
    <IconButton class="size-8!" :icon="NotebookText" :size="17" :label="$t('notes.shell.title')" :on="ui.sidebarMode === 'notes' && ui.sidebarOpen" @click="ui.sidebarMode === 'notes' && ui.sidebarOpen ? ui.showSidebar('hosts') : ui.showSidebar('notes')" />
    <div class="flex-1" />
    <IconButton class="size-8!" :icon="Settings" :size="17" :label="$t('nav.settings')" :combo="displayCombo(keymap.combos.openSettings)" :on="current.includes('settings')" @click="tabs.openSingleton('settings')" />
  </nav>
</template>
