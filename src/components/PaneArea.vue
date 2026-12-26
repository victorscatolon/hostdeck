<script setup lang="ts">
import { computed, reactive, ref, watchEffect } from "vue";
import { geometry, leaves, type Divider } from "@/lib/layout";
import { compact } from "@/lib/platform";
import { useTabs } from "@/stores/tabs";
import PaneFrame from "./PaneFrame.vue";

const tabs = useTabs();
const area = ref<HTMLElement | null>(null);
/** Tabs of a restored workspace only connect when seen for the first time. */
const visited = reactive(new Set<string>());
watchEffect(() => visited.add(tabs.activeId));

const views = computed(() => tabs.tabs.map((tab) => ({ tab, leaves: leaves(tab.root), ...geometry(tab.root) })));
const pct = (n: number) => `${n * 100}%`;

function drag(e: PointerEvent, tabId: string, d: Divider) {
  const box = area.value?.getBoundingClientRect();
  if (!box) return;
  const el = e.currentTarget as HTMLElement;
  el.setPointerCapture(e.pointerId);
  const total = (d.dir === "row" ? box.width : box.height) * d.span;
  let last = d.dir === "row" ? e.clientX : e.clientY;
  const move = (m: PointerEvent) => {
    const now = d.dir === "row" ? m.clientX : m.clientY;
    tabs.resize(tabId, d.splitId, d.index, (now - last) / total);
    last = now;
  };
  el.addEventListener("pointermove", move);
  el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
}
function nudge(e: KeyboardEvent, tabId: string, d: Divider) {
  const step = { ArrowLeft: -0.03, ArrowUp: -0.03, ArrowRight: 0.03, ArrowDown: 0.03 }[e.key];
  if (!step) return;
  e.preventDefault();
  tabs.resize(tabId, d.splitId, d.index, step);
}
</script>
<template>
  <div ref="area" class="relative min-h-0 flex-1">
    <template v-for="v in views" :key="v.tab.id">
      <div v-if="visited.has(v.tab.id)" v-show="v.tab.id === tabs.activeId" class="absolute inset-0">
        <PaneFrame
          v-for="l in v.leaves"
          v-show="!compact || v.tab.activeLeaf === l.id"
          :key="l.id"
          :leaf="l"
          :visible="v.tab.id === tabs.activeId && (!compact || v.tab.activeLeaf === l.id)"
          :active="v.tab.activeLeaf === l.id"
          :alone="v.leaves.length === 1"
          class="absolute"
          :style="compact ? { inset: 0 } : { left: pct(v.rects.get(l.id)!.x), top: pct(v.rects.get(l.id)!.y), width: pct(v.rects.get(l.id)!.w), height: pct(v.rects.get(l.id)!.h) }"
        />
        <div
          v-for="d in compact ? [] : v.dividers"
          :key="`${d.splitId}:${d.index}`"
          role="separator"
          tabindex="0"
          :aria-label="$t('tabs.resize')"
          :aria-orientation="d.dir === 'row' ? 'vertical' : 'horizontal'"
          class="absolute z-20 hover:bg-accent/50 focus-visible:bg-accent/50"
          :class="d.dir === 'row' ? '-ml-[3px] w-[6px] cursor-col-resize' : '-mt-[3px] h-[6px] cursor-row-resize'"
          :style="{ left: pct(d.x), top: pct(d.y), ...(d.dir === 'row' ? { height: pct(d.h) } : { width: pct(d.w) }) }"
          @pointerdown.prevent="drag($event, v.tab.id, d)"
          @keydown="nudge($event, v.tab.id, d)"
        />
      </div>
    </template>
  </div>
</template>
