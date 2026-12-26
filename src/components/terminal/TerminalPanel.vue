<script setup lang="ts">
import { History, KeySquare, Palette, ScrollText, SquareStack, X } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { compact } from "@/lib/platform";
import IconButton from "@/components/ui/IconButton.vue";
import type { TerminalDelivery, TerminalPanelTab } from "@/stores/tabs";
import type { Block, BlockTracker } from "@/lib/blocks";
import BlockList from "./BlockList.vue";
import CommandHistory from "./CommandHistory.vue";
import KeyList from "./KeyList.vue";
import SnippetList from "./SnippetList.vue";
import ThemeList from "./ThemeList.vue";

const props = defineProps<{ tab: TerminalPanelTab; hostId: string | null; /** Has no history of its own. */ onlyAll?: boolean; stamp: number; disabled: boolean; /** A saved connection has neither a shell nor a history of its own. */ bare?: boolean; tracker: BlockTracker; blocks: number }>();
const emit = defineEmits<{ "update:tab": [tab: TerminalPanelTab]; close: []; insert: [text: string]; run: [text: string]; deliver: [item: TerminalDelivery]; scroll: [block: Block]; output: [block: Block] }>();
const { t } = useI18n();
const ALL = [
  { id: "snippets", icon: ScrollText, label: "nav.snippets" },
  { id: "keys", icon: KeySquare, label: "terminal.keys" },
  { id: "history", icon: History, label: "terminal.history" },
  { id: "blocks", icon: SquareStack, label: "blocks.title" },
  { id: "themes", icon: Palette, label: "terminal.themes" },
] as const;
const TABS = computed(() => ALL.filter((x) => !props.bare || (x.id !== "history" && x.id !== "blocks")));
function move(e: KeyboardEvent, at: number) {
  const step = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
  if (!step) return;
  const next = (at + step + TABS.value.length) % TABS.value.length;
  emit("update:tab", TABS.value[next].id);
  ((e.currentTarget as HTMLElement).parentElement?.children[next] as HTMLElement | undefined)?.focus();
}
</script>
<template>
  <aside class="flex shrink-0 flex-col border-l border-line bg-panel" :class="compact ? 'absolute inset-y-0 right-0 z-20 w-[min(88%,340px)] shadow-pop' : 'w-[300px] max-w-[65%]'" :aria-label="t('terminal.panel')" @keydown.esc="emit('close')">
    <div class="flex items-center gap-1 border-b border-line p-1.5">
      <div role="tablist" class="flex flex-1 gap-0.5" :aria-label="t('terminal.panel')">
        <button
          v-for="(x, i) in TABS"
          :key="x.id"
          type="button"
          role="tab"
          class="icon-btn"
          :aria-selected="tab === x.id"
          :data-on="tab === x.id"
          :tabindex="tab === x.id ? 0 : -1"
          :aria-label="t(x.label)"
          :title="t(x.label)"
          @click="emit('update:tab', x.id)"
          @keydown="move($event, i)"
        >
          <component :is="x.icon" :size="15" :stroke-width="1.75" aria-hidden="true" />
        </button>
      </div>
      <IconButton :icon="X" :size="14" :label="t('common.close')" @click="emit('close')" />
    </div>
    <div role="tabpanel" class="min-h-0 flex-1" :aria-label="t(ALL.find((x) => x.id === tab)!.label)">
      <SnippetList v-if="tab === 'snippets'" :disabled="disabled" @insert="emit('insert', $event)" @run="emit('run', $event)" @deliver="emit('deliver', $event)" />
      <KeyList v-else-if="tab === 'keys'" :disabled="disabled" @deliver="emit('deliver', $event)" />
      <CommandHistory v-else-if="tab === 'history'" :host-id="hostId" :only-all="onlyAll" :stamp="stamp" :disabled="disabled" @insert="emit('insert', $event)" @run="emit('run', $event)" />
      <BlockList v-else-if="tab === 'blocks'" :tracker="tracker" :stamp="blocks" @scroll="emit('scroll', $event)" @output="emit('output', $event)" />
      <ThemeList v-else />
    </div>
  </aside>
</template>
