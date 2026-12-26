<script setup lang="ts">
import { ArrowLeftRight, FolderSync, ListFilter } from "@lucide/vue";
import { computed, onBeforeUnmount, ref } from "vue";
import { useI18n } from "vue-i18n";
import CompareDialog from "@/components/files/CompareDialog.vue";
import FilePanel from "@/components/files/FilePanel.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { FileRef } from "@/ipc/bindings/FileRef";
import { displayCombo } from "@/lib/combo";
import { drag } from "@/lib/file-drag";
import type { PaneSpec } from "@/lib/layout";
import { compact } from "@/lib/platform";
import { useKeymap } from "@/stores/keymap";
import { useTabs } from "@/stores/tabs";
type Spec = Extract<PaneSpec, { kind: "files" }>;
const props = defineProps<{ leafId: string; pane: Spec; visible: boolean; active: boolean }>();
const tabs = useTabs();
const keymap = useKeymap();
const { t } = useI18n();
type Side = "left" | "right";
const start = { left: props.pane.left, right: props.pane.right };
const left = ref<InstanceType<typeof FilePanel> | null>(null);
const right = ref<InstanceType<typeof FilePanel> | null>(null);
const panel = (s: Side) => (s === "left" ? left.value : right.value);
const activeSide = ref<Side>(props.pane.right.side.type === "remote" ? "right" : "left");
const ratio = ref(0.5);
const box = ref<HTMLElement | null>(null);
const comparing = ref<{ left: FileRef; right: FileRef } | null>(null);
const ready = computed(() => props.pane.left.path !== "" && props.pane.right.path !== "");

const navigated = (s: Side, ref: FileRef) => tabs.setPane(props.leafId, { ...props.pane, [s]: ref });
function compare() {
  const l = left.value?.current();
  const r = right.value?.current();
  if (l && r) comparing.value = { left: l, right: r };
}
const off = tabs.register(props.leafId, {
  focus: () => panel(activeSide.value)?.focus(),
  find: () => void panel(activeSide.value)?.openFilter(),
  snapshot: () => props.pane,
});
onBeforeUnmount(off);
function resize(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement;
  const rect = box.value!.getBoundingClientRect();
  el.setPointerCapture(e.pointerId);
  const move = (m: PointerEvent) => (ratio.value = Math.min(0.8, Math.max(0.2, (m.clientX - rect.left) / rect.width)));
  el.addEventListener("pointermove", move);
  el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
}
function onKey(e: KeyboardEvent) {
  // Tab switches panes when the focus is in a list, as in two-pane managers.
  if (e.key !== "Tab" || e.ctrlKey || e.altKey || !(e.target as Element).matches('[role="listbox"]')) return;
  e.preventDefault();
  activeSide.value = activeSide.value === "left" ? "right" : "left";
  panel(activeSide.value)?.focus();
}
</script>
<template>
  <div ref="box" class="grid h-full" :style="{ gridTemplateColumns: compact ? 'minmax(0,1fr)' : `minmax(0,${ratio}fr) 1px minmax(0,${1 - ratio}fr)` }" @keydown="onKey">
    <Teleport defer :to="`#pane-tools-${leafId}`">
      <IconButton v-if="compact" :icon="ArrowLeftRight" :size="15" :label="t('device.otherSide')" @click="activeSide = activeSide === 'left' ? 'right' : 'left'" />
      <IconButton :icon="ListFilter" :size="14" :label="t('files.filter')" :combo="displayCombo(keymap.combos.find)" @click="panel(activeSide)?.openFilter()" />
      <IconButton :icon="FolderSync" :size="14" :label="t('compare.title')" :disabled="!ready" @click="compare" />
    </Teleport>
    <FilePanel v-show="!compact || activeSide === 'left'" ref="left" :start="start.left" :label="t('files.leftPanel')" :active="active && activeSide === 'left'" :other="() => right?.current() ?? null" @activate="activeSide = 'left'" @navigated="navigated('left', $event)" />
    <div v-if="!compact" class="relative bg-line">
      <div role="separator" aria-orientation="vertical" tabindex="0" :aria-label="t('tabs.resize')" :aria-valuenow="Math.round(ratio * 100)" class="absolute inset-y-0 -left-[3px] z-10 w-[7px] cursor-col-resize hover:bg-accent/50 focus-visible:bg-accent/50" @pointerdown.prevent="resize" @keydown.left.prevent="ratio = Math.max(0.2, ratio - 0.03)" @keydown.right.prevent="ratio = Math.min(0.8, ratio + 0.03)" />
    </div>
    <FilePanel v-show="!compact || activeSide === 'right'" ref="right" :start="start.right" :label="t('files.rightPanel')" :active="active && activeSide === 'right'" :other="() => left?.current() ?? null" @activate="activeSide = 'right'" @navigated="navigated('right', $event)" />
    <CompareDialog v-if="comparing" v-bind="comparing" @close="((comparing = null), left?.refresh(), right?.refresh())" />
    <Teleport to="body">
      <div v-if="drag.active && active" class="pointer-events-none fixed left-0 top-0 z-[80] max-w-72 truncate rounded-md border border-accent bg-raised px-2 py-1 shadow-pop" :style="{ transform: `translate(${drag.x + 12}px, ${drag.y + 8}px)` }">{{ drag.label }}</div>
    </Teleport>
  </div>
</template>
