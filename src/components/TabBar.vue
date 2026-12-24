<script setup lang="ts">
import { ChevronDown, Folder, LayoutGrid, Plus, SquareTerminal, X } from "@lucide/vue";
import { computed, nextTick, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { openFiles, openLocalTerminal } from "@/lib/actions";
import { displayCombo } from "@/lib/combo";
import { findLeaf, leaves } from "@/lib/layout";
import { paneInfo } from "@/lib/pane-info";
import { useKeymap } from "@/stores/keymap";
import { DECK_TAB, useTabs, type Tab } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
import type { MenuItem } from "./ui/types";
import UiContextMenu from "./ui/UiContextMenu.vue";
import UiMenu from "./ui/UiMenu.vue";

const tabs = useTabs();
const ui = useUi();
const keymap = useKeymap();
const { t } = useI18n();
const strip = ref<HTMLElement | null>(null);

const views = computed(() =>
  tabs.tabs.map((tab) => {
    const all = leaves(tab.root);
    const main = paneInfo((findLeaf(tab.root, tab.activeLeaf) ?? all[0]).pane);
    return { tab, ...main, count: all.length, production: all.some((l) => paneInfo(l.pane).env === "production") };
  }),
);
watch(
  () => tabs.activeId,
  async () => {
    await nextTick();
    strip.value?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest", inline: "nearest" });
  },
);
const addItems = computed<MenuItem[]>(() => [
  { label: t("actions.localTerminal"), icon: SquareTerminal, shortcut: displayCombo(keymap.combos.localTerminal), run: () => openLocalTerminal() },
  { label: t("files.title"), icon: Folder, run: () => openFiles(null) },
]);
const menuFor = (tab: Tab): MenuItem[] =>
  tab.id === DECK_TAB
    ? [{ label: t("tabs.closeOthers"), run: () => void tabs.closeOthers(tab.id) }]
    : [
        { label: t("tabs.splitRight"), shortcut: displayCombo(keymap.combos.splitRight), run: () => tabs.duplicate(tab.activeLeaf, "row") },
        { label: t("tabs.splitDown"), shortcut: displayCombo(keymap.combos.splitDown), run: () => tabs.duplicate(tab.activeLeaf, "col") },
        { separator: true },
        { label: t("tabs.close"), run: () => void tabs.closeTab(tab.id) },
        { label: t("tabs.closeOthers"), run: () => void tabs.closeOthers(tab.id) },
      ];

/** Reordenar com ponteiro: o arrastar nativo não funciona na WebView2 com `onDragDropEvent` ligado. */
const dragging = ref<string | null>(null);
function startDrag(e: PointerEvent, id: string) {
  if (e.button !== 0) return;
  tabs.activate(id);
  if (id === DECK_TAB) return;
  const x0 = e.clientX;
  const move = (m: PointerEvent) => {
    if (!dragging.value && Math.abs(m.clientX - x0) < 6) return;
    dragging.value = id;
    const items = [...(strip.value?.querySelectorAll<HTMLElement>("[role=tab]") ?? [])];
    const over = items.findIndex((el) => {
      const r = el.getBoundingClientRect();
      return m.clientX >= r.left && m.clientX < r.right;
    });
    if (over > 0) tabs.move(id, over);
  };
  const end = () => {
    dragging.value = null;
    removeEventListener("pointermove", move);
    removeEventListener("pointerup", end);
    removeEventListener("pointercancel", end);
  };
  addEventListener("pointermove", move);
  addEventListener("pointerup", end);
  addEventListener("pointercancel", end);
}
async function onKey(e: KeyboardEvent, id: string) {
  const at = tabs.tabs.findIndex((x) => x.id === id);
  const to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.tabs.length - 1 }[e.key];
  if (e.key === "Delete") return void tabs.closeTab(id);
  if (to === undefined || !tabs.tabs[to]) return;
  e.preventDefault();
  tabs.activeId = tabs.tabs[to].id;
  await nextTick();
  strip.value?.querySelector<HTMLElement>('[aria-selected="true"]')?.focus();
}
</script>
<template>
  <div class="flex h-[34px] shrink-0 items-stretch border-b border-line bg-panel">
    <div ref="strip" role="tablist" :aria-label="$t('tabs.label')" class="flex min-w-0 overflow-x-auto [scrollbar-width:none]" @wheel.passive="strip && (strip.scrollLeft += $event.deltaY)">
      <UiContextMenu v-for="v in views" :key="v.tab.id" :items="menuFor(v.tab)">
        <div
          role="tab"
          :aria-selected="v.tab.id === tabs.activeId"
          :aria-label="v.production ? `${v.title}, ${$t('env.production')}` : v.title"
          :tabindex="v.tab.id === tabs.activeId ? 0 : -1"
          :title="v.subtitle || v.title"
          class="group relative flex shrink-0 items-center gap-1.5 border-r border-line pl-3 focus-visible:-outline-offset-2"
          :class="[
            v.tab.id === tabs.activeId ? 'bg-bg text-text' : 'text-muted hover:bg-hover',
            v.tab.id === DECK_TAB ? 'pr-3' : 'max-w-[220px] pr-1',
            dragging === v.tab.id && 'opacity-60',
          ]"
          @pointerdown="startDrag($event, v.tab.id)"
          @mousedown.middle.prevent
          @auxclick="$event.button === 1 && tabs.closeTab(v.tab.id)"
          @keydown="onKey($event, v.tab.id)"
        >
          <span v-if="v.production" class="prod-strip absolute inset-x-0 top-0 h-[3px]!" />
          <span v-else-if="v.tab.id === tabs.activeId" class="absolute inset-x-0 top-0 h-[2px] bg-accent" />
          <component :is="v.icon" :size="14" :stroke-width="1.75" class="shrink-0" aria-hidden="true" />
          <span class="truncate">{{ v.title }}</span>
          <span v-if="v.count > 1" class="rounded-sm bg-hover px-1 text-2xs tabular-nums">{{ v.count }}</span>
          <button
            v-if="v.tab.id !== DECK_TAB"
            type="button"
            tabindex="-1"
            class="icon-btn size-5! opacity-0 group-hover:opacity-100 group-aria-selected:opacity-100"
            :aria-label="$t('tabs.closeNamed', { name: v.title })"
            @pointerdown.stop
            @click.stop="tabs.closeTab(v.tab.id)"
          >
            <X :size="12" aria-hidden="true" />
          </button>
        </div>
      </UiContextMenu>
    </div>
    <UiMenu :items="addItems">
      <button type="button" class="icon-btn mx-1 self-center" :aria-label="$t('tabs.new')" :title="$t('tabs.new')"><Plus :size="15" aria-hidden="true" /></button>
    </UiMenu>
    <div class="flex-1" />
    <button type="button" class="btn btn-quiet mr-1 h-[26px]! self-center text-muted" @click="ui.open('workspaces', {})">
      <LayoutGrid :size="14" aria-hidden="true" />{{ $t("workspaces.title") }}<ChevronDown :size="13" aria-hidden="true" />
    </button>
  </div>
</template>
