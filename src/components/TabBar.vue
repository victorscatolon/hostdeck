<script setup lang="ts">
import { ChevronDown, Folder, GitBranch, LayoutGrid, Plus, SquareTerminal, X } from "@lucide/vue";
import { computed, nextTick, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { openFiles, openLocalTerminal, profileMenu } from "@/lib/actions";
import { displayCombo } from "@/lib/combo";
import { findLeaf, leaves } from "@/lib/layout";
import { paneInfo } from "@/lib/pane-info";
import { vTip } from "@/lib/tooltip";
import { useKeymap } from "@/stores/keymap";
import { DECK_TAB, useTabs, type Tab } from "@/stores/tabs";
import { useTerminals } from "@/stores/terminals";
import { useUi } from "@/stores/ui";
import type { MenuItem } from "./ui/types";
import UiContextMenu from "./ui/UiContextMenu.vue";
import UiMenu from "./ui/UiMenu.vue";

defineProps<{ vertical?: boolean }>();
const tabs = useTabs();
const terminals = useTerminals();
const ui = useUi();
const keymap = useKeymap();
const { t } = useI18n();
const strip = ref<HTMLElement | null>(null);

const views = computed(() =>
  tabs.tabs.map((tab) => {
    const all = leaves(tab.root);
    const shown = findLeaf(tab.root, tab.activeLeaf) ?? all[0];
    const states = all.flatMap((l) => terminals.live.get(l.id) ?? []);
    return {
      tab,
      ...paneInfo(shown.pane, shown.id),
      count: all.length,
      production: all.some((l) => paneInfo(l.pane).env === "production"),
      branch: terminals.live.get(shown.id)?.branch ?? null,
      running: states.some((s) => s.running !== null),
      attention: states.find((s) => s.attention === "failed")?.attention ?? states.find((s) => s.attention)?.attention ?? null,
    };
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
  { separator: true },
  ...profileMenu(),
  { separator: true },
  { label: t("files.title"), icon: Folder, run: () => openFiles(null) },
]);
const reopenItem = computed((): MenuItem => ({ label: t("actions.reopenTab"), shortcut: displayCombo(keymap.combos.reopenTab), disabled: !tabs.closed.length, run: () => tabs.reopen() }));
const menuFor = (tab: Tab): MenuItem[] =>
  tab.id === DECK_TAB
    ? [{ label: t("tabs.closeOthers"), run: () => void tabs.closeOthers(tab.id) }, reopenItem.value]
    : [
        { label: t("tabs.splitRight"), shortcut: displayCombo(keymap.combos.splitRight), run: () => tabs.duplicate(tab.activeLeaf, "row") },
        { label: t("tabs.splitDown"), shortcut: displayCombo(keymap.combos.splitDown), run: () => tabs.duplicate(tab.activeLeaf, "col") },
        { separator: true },
        { label: t("tabs.close"), run: () => void tabs.closeTab(tab.id) },
        { label: t("tabs.closeOthers"), run: () => void tabs.closeOthers(tab.id) },
        reopenItem.value,
      ];

/** Pointer reordering: native dragging does not work in WebView2 with `onDragDropEvent` on. */
const dragging = ref<string | null>(null);
function startDrag(e: PointerEvent, id: string) {
  if (e.button !== 0) return;
  tabs.activate(id);
  if (id === DECK_TAB) return;
  const { clientX: x0, clientY: y0 } = e;
  const move = (m: PointerEvent) => {
    if (!dragging.value && Math.hypot(m.clientX - x0, m.clientY - y0) < 6) return;
    dragging.value = id;
    const items = [...(strip.value?.querySelectorAll<HTMLElement>("[role=tab]") ?? [])];
    const over = items.findIndex((el) => {
      const r = el.getBoundingClientRect();
      return m.clientX >= r.left && m.clientX < r.right && m.clientY >= r.top - 8 && m.clientY < r.bottom + 8;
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
  const to = { ArrowRight: at + 1, ArrowDown: at + 1, ArrowLeft: at - 1, ArrowUp: at - 1, Home: 0, End: tabs.tabs.length - 1 }[e.key];
  if (e.key === "Delete") return void tabs.closeTab(id);
  if (to === undefined || !tabs.tabs[to]) return;
  e.preventDefault();
  tabs.activeId = tabs.tabs[to].id;
  await nextTick();
  strip.value?.querySelector<HTMLElement>('[aria-selected="true"]')?.focus();
}
</script>
<template>
  <div class="flex shrink-0 items-stretch border-line bg-panel" :class="vertical ? 'w-[210px] flex-col border-r' : 'h-[34px] border-b'">
    <div ref="strip" role="tablist" :aria-label="$t('tabs.label')" :aria-orientation="vertical ? 'vertical' : 'horizontal'" class="flex min-h-0 min-w-0 [scrollbar-width:none]" :class="vertical ? 'flex-col overflow-y-auto' : 'overflow-x-auto'" @wheel.passive="strip && !vertical && (strip.scrollLeft += $event.deltaY)">
      <UiContextMenu v-for="v in views" :key="v.tab.id" :items="menuFor(v.tab)">
        <div
          v-tip="{ text: v.title, detail: v.subtitle || undefined, side: vertical ? 'right' : 'bottom' }"
          role="tab"
          :aria-selected="v.tab.id === tabs.activeId"
          :aria-label="v.production ? `${v.title}, ${$t('env.production')}` : v.title"
          :tabindex="v.tab.id === tabs.activeId ? 0 : -1"
          class="group relative flex shrink-0 items-center gap-1.5 border-line pl-3 focus-visible:-outline-offset-2"
          :class="[
            v.tab.id === tabs.activeId ? 'bg-bg text-text' : 'text-muted hover:bg-hover',
            vertical ? 'min-h-[34px] border-b py-1' : 'border-r',
            v.tab.id === DECK_TAB ? 'pr-3' : vertical ? 'pr-1' : 'max-w-[240px] pr-1',
            dragging === v.tab.id && 'opacity-60',
          ]"
          @pointerdown="startDrag($event, v.tab.id)"
          @mousedown.middle.prevent
          @auxclick="$event.button === 1 && tabs.closeTab(v.tab.id)"
          @keydown="onKey($event, v.tab.id)"
        >
          <span v-if="v.production" class="prod-strip absolute inset-x-0 top-0 h-[3px]!" />
          <span v-else-if="v.tab.id === tabs.activeId && vertical" class="absolute inset-y-0 left-0 w-[2px] bg-accent" />
          <span v-else-if="v.tab.id === tabs.activeId" class="absolute inset-x-0 top-0 h-[2px] bg-accent" />
          <component :is="v.icon" :size="14" :stroke-width="1.75" class="shrink-0" aria-hidden="true" />
          <span class="min-w-0" :class="vertical && 'flex-1'">
            <span class="block truncate">{{ v.title }}</span>
            <span v-if="vertical && v.subtitle" class="block truncate text-2xs text-faint">{{ v.subtitle }}</span>
          </span>
          <span v-if="v.branch && !vertical" class="flex min-w-0 shrink-[99] items-center gap-0.5 text-2xs text-faint"><GitBranch :size="11" class="shrink-0" aria-hidden="true" /><span class="truncate">{{ v.branch }}</span></span>
          <span
            v-if="v.attention || v.running"
            v-tip="t(v.attention === 'failed' ? 'tabs.failed' : v.attention ? 'tabs.done' : 'blocks.running')"
            role="img"
            class="size-1.5 shrink-0 rounded-full"
            :class="v.attention === 'failed' ? 'bg-danger' : v.attention ? 'bg-accent' : 'border border-accent'"
            :aria-label="t(v.attention === 'failed' ? 'tabs.failed' : v.attention ? 'tabs.done' : 'blocks.running')"
          />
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
      <button v-tip="$t('tabs.new')" type="button" class="icon-btn mx-1 self-center" :class="vertical && 'my-1'" :aria-label="$t('tabs.new')"><Plus :size="15" aria-hidden="true" /></button>
    </UiMenu>
    <div class="flex-1" />
    <button type="button" class="btn btn-quiet h-[26px]! self-center text-muted" :class="vertical ? 'my-1' : 'mr-1'" @click="ui.open('workspaces', {})">
      <LayoutGrid :size="14" aria-hidden="true" />{{ $t("workspaces.title") }}<ChevronDown :size="13" aria-hidden="true" />
    </button>
  </div>
</template>
