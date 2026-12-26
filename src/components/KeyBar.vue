<script setup lang="ts">
import { Keyboard } from "@lucide/vue";
import { onBeforeUnmount } from "vue";
import { useI18n } from "vue-i18n";
import { TOUCH_KEYS, type Modifiers, type TouchKey } from "@/lib/touch-keys";

/** Over the keyboard of the phone. The keys do not take the focus, which would close it. */
defineProps<{ disabled?: boolean }>();
const emit = defineEmits<{ key: [key: TouchKey]; keyboard: [] }>();
const mods = defineModel<Modifiers>({ required: true });
const { t } = useI18n();
const toggle = (name: keyof Modifiers) => (mods.value = { ...mods.value, [name]: !mods.value[name] });

const REPEATS = /^(Arrow|Page|Delete)/;
let timer: ReturnType<typeof setTimeout> | undefined;
function press(key: TouchKey) {
  emit("key", key);
  if (!REPEATS.test(key.key)) return;
  const again = () => {
    emit("key", key);
    timer = setTimeout(again, 60);
  };
  timer = setTimeout(again, 400);
}
const release = () => clearTimeout(timer);
onBeforeUnmount(release);
/** Only a tap counts: the bar also scrolls sideways. */
let from = 0;
function down(e: PointerEvent, key: TouchKey) {
  from = e.clientX;
  if (REPEATS.test(key.key)) press(key);
}
function up(e: PointerEvent, key: TouchKey) {
  release();
  if (!REPEATS.test(key.key) && Math.abs(e.clientX - from) < 10) press(key);
}
</script>
<template>
  <div role="toolbar" class="flex h-11 shrink-0 items-stretch border-t border-line bg-panel" :aria-label="t('device.keys')" data-test="key-bar">
    <div class="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto px-1.5 [scrollbar-width:none]">
      <button v-for="m in (['ctrl', 'alt'] as const)" :key="m" type="button" class="touch-key" :aria-pressed="mods[m]" :disabled="disabled" @pointerdown.prevent @mousedown.prevent @click="toggle(m)">{{ m === "ctrl" ? "Ctrl" : "Alt" }}</button>
      <button v-for="k in TOUCH_KEYS" :key="k.key" type="button" class="touch-key" :aria-label="k.key" :disabled="disabled" @pointerdown.prevent="down($event, k)" @mousedown.prevent @pointerup="up($event, k)" @pointercancel="release" @pointerleave="release">{{ k.label }}</button>
    </div>
    <button type="button" class="grid w-12 shrink-0 place-items-center border-l border-line text-muted" :aria-label="t('device.keyboard')" @pointerdown.prevent @mousedown.prevent @click="emit('keyboard')"><Keyboard :size="18" aria-hidden="true" /></button>
  </div>
</template>
<style scoped>
.touch-key {
  flex-shrink: 0;
  min-width: 38px;
  height: 34px;
  padding: 0 9px;
  border-radius: 5px;
  background: var(--raised);
  font-family: var(--font-mono);
  font-size: 13px;
}
.touch-key:active,
.touch-key[aria-pressed="true"] {
  background: var(--accent);
  color: var(--on-accent);
}
.touch-key:disabled {
  opacity: 0.45;
}
</style>
