<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { targetLabel } from "@/lib/notes/markdown/links";
import { provideNote, type NoteContext } from "@/lib/notes/markdown/context";
import NoteEmbed from "./NoteEmbed.vue";

/** What a link points to, next to it. Opened by the keyboard, it takes the focus and Esc closes it. */
const props = defineProps<{ target: string; at: DOMRect; context: NoteContext; focus: boolean }>();
const emit = defineEmits<{ close: [refocus: boolean]; enter: []; leave: [] }>();
provideNote({ ...props.context, compact: false, toggleTask: undefined, goTo: undefined });
const box = ref<HTMLElement | null>(null);
const WIDTH = 460;
const HEIGHT = 340;
const style = computed(() => {
  const below = innerHeight - props.at.bottom > HEIGHT || innerHeight - props.at.bottom > props.at.top;
  return { left: `${Math.max(8, Math.min(props.at.left, innerWidth - WIDTH - 8))}px`, width: `${WIDTH}px`, maxHeight: `${HEIGHT}px`, ...(below ? { top: `${props.at.bottom + 4}px` } : { bottom: `${innerHeight - props.at.top + 4}px` }) };
});
const outside = (e: Event) => !box.value?.contains(e.target as Node) && emit("close", false);
onMounted(() => {
  if (props.focus) box.value?.focus();
  addEventListener("pointerdown", outside, true);
});
onBeforeUnmount(() => removeEventListener("pointerdown", outside, true));
</script>
<template>
  <Teleport to="body">
    <div
      ref="box" role="dialog" tabindex="-1" :aria-label="$t('notes.editor.preview', { name: targetLabel(target) })" :style="style"
      class="md md-preview fixed z-40 overflow-auto rounded-lg border border-line bg-raised px-4 py-2 shadow-pop outline-none"
      @keydown.escape.stop="emit('close', focus)" @pointerenter="emit('enter')" @pointerleave="emit('leave')"
    ><NoteEmbed :target="target" label="" /></div>
  </Teleport>
</template>
