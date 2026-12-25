<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { followTips, placeTip, shown, TIP_ID } from "@/lib/tooltip";
const box = ref<HTMLElement | null>(null);
const place = ref<ReturnType<typeof placeTip> | null>(null);
watch(shown, async (now, before) => {
  // Another element: measured before it shows up, and the entrance runs again.
  if (now?.el !== before?.el) place.value = null;
  if (!now) return;
  await nextTick();
  if (!box.value || shown.value !== now) return;
  const size = { width: box.value.offsetWidth, height: box.value.offsetHeight };
  place.value = placeTip(now.el.getBoundingClientRect(), size, { width: innerWidth, height: innerHeight }, now.tip.side ?? "bottom");
});
let off: (() => void) | undefined;
onMounted(() => (off = followTips()));
onBeforeUnmount(() => off?.());
</script>
<template>
  <Teleport to="body">
    <div v-if="shown" :id="TIP_ID" ref="box" role="tooltip" class="tip" :data-side="place?.side" :style="{ left: `${place?.left ?? 0}px`, top: `${place?.top ?? 0}px`, '--arrow': `${place?.arrow ?? 0}px` }">
      <span class="flex items-center gap-2"><span class="tip-text">{{ shown.tip.text }}</span><kbd v-if="shown.tip.combo" class="tip-key">{{ shown.tip.combo }}</kbd></span>
      <span v-if="shown.tip.detail" class="tip-detail">{{ shown.tip.detail }}</span>
    </div>
  </Teleport>
</template>
<style scoped>
.tip {
  position: fixed;
  z-index: 90;
  max-width: min(340px, calc(100vw - 12px));
  padding: 5px 9px;
  border: 1px solid var(--line);
  border-radius: 7px;
  background: var(--raised);
  box-shadow: var(--shadow);
  color: var(--text);
  font-size: 12px;
  font-weight: 500;
  line-height: 16px;
  pointer-events: none;
  visibility: hidden;
}
.tip[data-side] {
  visibility: visible;
  animation: tip-in 0.13s cubic-bezier(0.2, 0.8, 0.3, 1);
}
.tip[data-side="right"] {
  --from: translateX(-4px);
}
.tip[data-side="left"] {
  --from: translateX(4px);
}
.tip[data-side="bottom"] {
  --from: translateY(-4px);
}
.tip[data-side="top"] {
  --from: translateY(4px);
}
/* The arrow: a square on its corner, with the two outer edges drawn. */
.tip::before {
  content: "";
  position: absolute;
  width: 8px;
  height: 8px;
  border: 1px solid var(--line);
  border-right-color: transparent;
  border-bottom-color: transparent;
  border-top-left-radius: 2px;
  background: linear-gradient(135deg, var(--raised) 50%, transparent 50%);
}
.tip[data-side="right"]::before {
  left: -5px;
  top: calc(var(--arrow) - 5px);
  transform: rotate(-45deg);
}
.tip[data-side="left"]::before {
  right: -5px;
  top: calc(var(--arrow) - 5px);
  transform: rotate(135deg);
}
.tip[data-side="bottom"]::before {
  top: -5px;
  left: calc(var(--arrow) - 5px);
  transform: rotate(45deg);
}
.tip[data-side="top"]::before {
  bottom: -5px;
  left: calc(var(--arrow) - 5px);
  transform: rotate(225deg);
}
.tip-text {
  min-width: 0;
  overflow-wrap: anywhere;
}
.tip-key {
  flex-shrink: 0;
  padding: 0 5px;
  border: 1px solid var(--line);
  border-radius: 4px;
  background: var(--panel);
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 400;
  color: var(--muted);
}
.tip-detail {
  display: block;
  margin-top: 1px;
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 400;
  color: var(--muted);
  overflow-wrap: anywhere;
}
@keyframes tip-in {
  from {
    opacity: 0;
    transform: var(--from);
  }
}
</style>
