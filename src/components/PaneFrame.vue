<script setup lang="ts">
import { Columns2, GalleryHorizontal, Rows2, X } from "@lucide/vue";
import { computed, defineAsyncComponent, type Component } from "vue";
import { displayCombo } from "@/lib/combo";
import { leaves, type Leaf, type PaneKind } from "@/lib/layout";
import { paneInfo } from "@/lib/pane-info";
import { compact } from "@/lib/platform";
import { useConnections } from "@/stores/connections";
import { useKeymap } from "@/stores/keymap";
import { useTabs } from "@/stores/tabs";
import { useVault } from "@/stores/vault";
import DeckView from "@/views/DeckView.vue";
import EnvBadge from "./EnvBadge.vue";
import StateDot from "./StateDot.vue";
import IconButton from "./ui/IconButton.vue";

const props = defineProps<{ leaf: Leaf; visible: boolean; active: boolean; alone: boolean }>();
const tabs = useTabs();
const keymap = useKeymap();
const connections = useConnections();
const info = computed(() => paneInfo(props.leaf.pane, props.leaf.id));

// The deck opens with the app; the rest is only downloaded when used.
const VIEWS: Record<PaneKind, Component> = {
  deck: DeckView,
  terminals: defineAsyncComponent(() => import("@/views/TerminalsView.vue")),
  terminal: defineAsyncComponent(() => import("@/views/TerminalPane.vue")),
  desktop: defineAsyncComponent(() => import("@/views/DesktopPane.vue")),
  files: defineAsyncComponent(() => import("@/views/FilesPane.vue")),
  editor: defineAsyncComponent(() => import("@/views/EditorPane.vue")),
  database: defineAsyncComponent(() => import("@/views/DatabasePane.vue")),
  note: defineAsyncComponent(() => import("@/views/notes/NotePane.vue")),
  noteGraph: defineAsyncComponent(() => import("@/views/notes/NoteGraphPane.vue")),
  noteFile: defineAsyncComponent(() => import("@/views/notes/NoteFilePane.vue")),
  apis: defineAsyncComponent(() => import("@/views/ApisView.vue")),
  api: defineAsyncComponent(() => import("@/views/ApiPane.vue")),
  apiRun: defineAsyncComponent(() => import("@/components/api/runner/RunnerPane.vue")),
  tunnels: defineAsyncComponent(() => import("@/views/TunnelsView.vue")),
  containers: defineAsyncComponent(() => import("@/views/ContainersView.vue")),
  snippets: defineAsyncComponent(() => import("@/views/SnippetsView.vue")),
  git: defineAsyncComponent(() => import("@/views/forge/GitView.vue")),
  pull: defineAsyncComponent(() => import("@/views/forge/PullPane.vue")),
  issue: defineAsyncComponent(() => import("@/views/forge/IssuePane.vue")),
  dashboards: defineAsyncComponent(() => import("@/views/observe/DashboardsView.vue")),
  dashboard: defineAsyncComponent(() => import("@/views/observe/DashboardPane.vue")),
  boards: defineAsyncComponent(() => import("@/views/boards/BoardsView.vue")),
  board: defineAsyncComponent(() => import("@/views/boards/BoardPane.vue")),
  card: defineAsyncComponent(() => import("@/views/boards/CardPane.vue")),
  explore: defineAsyncComponent(() => import("@/views/observe/ExplorePane.vue")),
  service: defineAsyncComponent(() => import("@/views/observe/ServicePane.vue")),
  credentials: defineAsyncComponent(() => import("@/views/CredentialsView.vue")),
  identities: defineAsyncComponent(() => import("@/views/IdentitiesView.vue")),
  agents: defineAsyncComponent(() => import("@/views/AgentsView.vue")),
  sync: defineAsyncComponent(() => import("@/views/SyncView.vue")),
  settings: defineAsyncComponent(() => import("@/views/SettingsView.vue")),
};
const vault = useVault();
/** These show content of the vault; `NotePane` takes care of the texts. */
const shown = computed(() => vault.ready || !["noteGraph", "noteFile", "apis", "api", "apiRun", "containers", "agents", "dashboard", "board", "card", "explore", "service", "git", "pull", "issue"].includes(props.leaf.pane.kind));
/** Only one pane fits: the others of the tab are one tap away. */
const others = computed(() => (compact.value ? leaves(tabs.tabs.find((x) => leaves(x.root).some((l) => l.id === props.leaf.id))?.root ?? tabs.active.root) : []));
const at = computed(() => others.value.findIndex((l) => l.id === props.leaf.id));
const isDeck = computed(() => props.leaf.pane.kind === "deck");
</script>
<template>
  <section
    class="flex min-h-0 min-w-0 flex-col overflow-hidden border-l border-t border-line bg-bg -ml-px -mt-px"
    :aria-label="info.title"
    @pointerdown.capture="tabs.focusLeaf(leaf.id)"
    @focusin="visible && !active && tabs.focusLeaf(leaf.id)"
  >
    <header v-if="!isDeck" class="flex h-[30px] touch:h-10 shrink-0 items-center gap-2 border-b border-line pl-3 pr-1" :class="!active && !alone && 'text-muted'">
      <StateDot v-if="info.hostId" :state="connections.stateOf(info.hostId)" />
      <span v-if="!compact" class="shrink-0 font-semibold">{{ info.title }}</span>
      <span class="min-w-0 truncate font-mono text-xs text-muted">{{ info.subtitle }}</span>
      <EnvBadge :env="info.env" />
      <div class="min-w-0 flex-1" />
      <div :id="`pane-tools-${leaf.id}`" class="flex shrink-0 items-center gap-0.5" />
      <button v-if="others.length > 1" type="button" class="btn btn-quiet h-7! px-2! text-xs tabular-nums" :aria-label="$t('device.nextPane', { at: at + 1, total: others.length })" @click="tabs.focusLeaf(others[(at + 1) % others.length].id)"><GalleryHorizontal :size="14" aria-hidden="true" />{{ at + 1 }}/{{ others.length }}</button>
      <IconButton v-if="!compact" :icon="Columns2" :size="14" :label="$t('tabs.splitRight')" :combo="displayCombo(keymap.combos.splitRight)" @click="tabs.duplicate(leaf.id, 'row')" />
      <IconButton v-if="!compact" :icon="Rows2" :size="14" :label="$t('tabs.splitDown')" :combo="displayCombo(keymap.combos.splitDown)" @click="tabs.duplicate(leaf.id, 'col')" />
      <IconButton :icon="X" :size="14" :label="$t('tabs.closePane')" :combo="displayCombo(keymap.combos.closePane)" @click="tabs.closeLeaf(leaf.id)" />
    </header>
    <div v-if="info.env === 'production'" class="prod-strip" role="note" :aria-label="$t('env.productionNote')" />
    <div class="relative min-h-0 flex-1">
      <component :is="VIEWS[leaf.pane.kind]" v-if="shown" :leaf-id="leaf.id" :pane="leaf.pane" :visible="visible" :active="active && visible" />
    </div>
  </section>
</template>
