<script setup lang="ts">
/** Drawn over the terminal: separators, the state of each command and the one that scrolled out of view. */
import { Bookmark, Copy, ListFilter, Play, SquareTerminal, X } from "@lucide/vue";
import type { IDisposable, Terminal } from "@xterm/xterm";
import { computed, onBeforeUnmount, onMounted, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import { formatDuration, type Block, type BlockTracker } from "@/lib/blocks";
import { copyText } from "@/lib/clipboard";

const props = defineProps<{ term: Terminal; tracker: BlockTracker; stamp: number; selected: Block | null; visible: boolean }>();
const emit = defineEmits<{ select: [block: Block | null]; output: [block: Block]; again: [block: Block]; filter: [block: Block]; scroll: [block: Block] }>();
const { t } = useI18n();

interface Drawn {
  block: Block;
  top: number;
  height: number;
  /** The first row of the block is on screen. */
  starts: boolean;
}
const drawn = shallowRef<Drawn[]>([]);
/** Command whose output is at the top of the screen, with its own line above it. */
const above = shallowRef<Block | null>(null);

function measure() {
  frame = 0;
  const { term, tracker } = props;
  const height = term.element?.querySelector(".xterm-screen")?.clientHeight ?? 0;
  if (!props.visible || !height || term.buffer.active.type === "alternate") {
    drawn.value = [];
    above.value = null;
    return;
  }
  const row = height / term.rows;
  const first = term.buffer.active.viewportY;
  const last = first + term.rows;
  const next: Drawn[] = [];
  let hidden: Block | null = null;
  // From the end: what is on screen is usually the most recent.
  for (let i = tracker.blocks.length - 1; i >= 0; i--) {
    const block = tracker.blocks[i];
    const span = tracker.span(block);
    if (span.bottom <= first) break;
    if (span.top >= last) continue;
    if (span.output <= first && span.bottom > first + 1) hidden = block;
    const top = Math.max(span.top, first);
    next.push({ block, top: (top - first) * row, height: (Math.min(span.bottom, last) - top) * row, starts: span.top >= first });
  }
  drawn.value = next;
  above.value = hidden;
}
let frame = 0;
const schedule = () => (frame ||= requestAnimationFrame(measure));
let listeners: IDisposable[] = [];
onMounted(() => {
  listeners = [props.term.onRender(schedule), props.term.onScroll(schedule), props.term.buffer.onBufferChange(schedule)];
  schedule();
});
onBeforeUnmount(() => {
  cancelAnimationFrame(frame);
  for (const l of listeners) l.dispose();
});
watch(() => [props.stamp, props.selected, props.visible], schedule);

const failed = (b: Block) => b.exitCode !== null && b.exitCode !== 0;
function status(b: Block) {
  if (b.finishedAt === null) return t("blocks.running");
  const time = formatDuration(b.finishedAt - b.startedAt);
  return failed(b) ? `${t("blocks.exit", { code: b.exitCode })} · ${time}` : time;
}
// Blocks are not reactive: `stamp` says when one changed.
const chosen = computed(() => (props.stamp >= 0 ? drawn.value.find((d) => d.block === props.selected) : undefined));
const name = (b: Block) => b.command.split("\n")[0] || t("blocks.unknown");
</script>
<template>
  <div class="pointer-events-none absolute inset-x-0 bottom-0 top-1 overflow-hidden" data-test="blocks" :data-stamp="stamp">
    <template v-for="d in drawn" :key="d.block.id">
      <div v-if="d.starts && d.top > 0" class="absolute inset-x-0 h-px bg-edge/40" :style="{ top: `${d.top}px` }" />
      <button
        type="button"
        tabindex="-1"
        class="group pointer-events-auto absolute left-0 w-2.5"
        :style="{ top: `${d.top + 1}px`, height: `${Math.max(2, d.height - 2)}px` }"
        :aria-label="t('blocks.select', { name: name(d.block) })"
        :title="`${name(d.block)}\n${status(d.block)}`"
        @click="emit('select', d.block === selected ? null : d.block)"
      >
        <span
          class="absolute inset-y-0 left-0.5 w-[3px] rounded-full group-hover:w-[5px]"
          :class="failed(d.block) ? 'bg-danger' : d.block.finishedAt === null ? 'bg-accent' : d.block === selected ? 'bg-accent' : 'bg-edge/50'"
        />
        <Bookmark v-if="d.block.bookmarked && d.starts" :size="10" class="absolute left-0 top-0.5 fill-accent text-accent" aria-hidden="true" />
      </button>
    </template>
    <div v-if="chosen" class="absolute inset-x-0 bg-accent/10 shadow-[inset_0_0_0_1px_var(--accent)]" :style="{ top: `${chosen.top}px`, height: `${chosen.height}px` }" />
    <button
      v-if="above && !(chosen && chosen.top === 0)"
      type="button"
      data-test="sticky-command"
      class="pointer-events-auto absolute inset-x-0 top-0 flex h-6 items-center gap-2 border-b border-line bg-raised pl-3 pr-4 text-left text-xs shadow-pop"
      :title="t('blocks.goToStart')"
      @click="emit('scroll', above)"
    >
      <SquareTerminal :size="12" class="shrink-0 text-faint" aria-hidden="true" />
      <span class="min-w-0 flex-1 truncate font-mono">{{ name(above) }}</span>
      <span class="shrink-0" :class="failed(above) ? 'text-danger' : 'text-muted'">{{ status(above) }}</span>
    </button>
    <div
      v-if="chosen"
      role="toolbar"
      :aria-label="t('blocks.actions')"
      class="pointer-events-auto absolute right-4 flex items-center gap-0.5 rounded-md border border-line bg-raised p-0.5 pl-2 shadow-pop"
      :style="{ top: `${chosen.top + 3}px` }"
    >
      <span class="pr-1 text-xs tabular-nums" :class="failed(chosen.block) ? 'text-danger' : 'text-muted'">{{ status(chosen.block) }}</span>
      <IconButton :icon="SquareTerminal" :size="13" :label="t('blocks.copyCommand')" @click="copyText(chosen.block.command)" />
      <IconButton :icon="Copy" :size="13" :label="t('blocks.copyOutput')" @click="emit('output', chosen.block)" />
      <IconButton :icon="Play" :size="13" :label="t('blocks.again')" :disabled="!chosen.block.command" @click="emit('again', chosen.block)" />
      <IconButton :icon="ListFilter" :size="13" :label="t('blocks.filter')" @click="emit('filter', chosen.block)" />
      <IconButton :icon="Bookmark" :size="13" :label="t(chosen.block.bookmarked ? 'blocks.unbookmark' : 'blocks.bookmark')" :on="chosen.block.bookmarked" @click="tracker.toggleBookmark(chosen.block)" />
      <IconButton :icon="X" :size="13" :label="t('common.close')" @click="emit('select', null)" />
    </div>
  </div>
</template>
