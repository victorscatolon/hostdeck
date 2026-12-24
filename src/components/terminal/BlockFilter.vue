<script setup lang="ts">
import { CaseSensitive, Copy, Regex, X } from "@lucide/vue";
import { computed, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import type { Block, BlockTracker } from "@/lib/blocks";
import { copyText } from "@/lib/clipboard";

const props = defineProps<{ block: Block; tracker: BlockTracker; stamp: number }>();
const emit = defineEmits<{ close: []; row: [row: number] }>();
const { t } = useI18n();
const SHOWN = 500;
const query = ref("");
const caseSensitive = ref(false);
const regex = ref(false);
const input = ref<HTMLInputElement | null>(null);
onMounted(() => input.value?.focus());

// The tracker is not reactive: `stamp` says when it changed.
const lines = computed(() => (props.stamp >= 0 ? props.tracker.lines(props.block) : []));
/** `null` with an incomplete regular expression. */
const pattern = computed(() => {
  const text = regex.value ? query.value : query.value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  try {
    return new RegExp(text, caseSensitive.value ? "" : "i");
  } catch {
    return null;
  }
});
const found = computed(() => (pattern.value ? lines.value.filter((l) => l.text.trim() && pattern.value!.test(l.text)) : []));
</script>
<template>
  <section class="absolute inset-x-2 bottom-2 z-20 flex max-h-[70%] flex-col rounded-lg border border-line bg-raised shadow-pop" :aria-label="t('blocks.filter')" @keydown.esc.stop="emit('close')" @contextmenu.stop>
    <header class="flex items-center gap-0.5 border-b border-line p-1.5">
      <input ref="input" v-model="query" type="text" class="field" :placeholder="t('blocks.filterPlaceholder', { name: block.command.split('\n')[0] })" :aria-label="t('blocks.filter')" spellcheck="false" />
      <span class="shrink-0 px-2 text-xs tabular-nums text-muted" aria-live="polite">{{ t("blocks.filterCount", { n: found.length, total: lines.length }) }}</span>
      <IconButton :icon="CaseSensitive" :label="t('terminal.caseSensitive')" :aria-pressed="caseSensitive" @click="caseSensitive = !caseSensitive" />
      <IconButton :icon="Regex" :label="t('terminal.regex')" :aria-pressed="regex" @click="regex = !regex" />
      <IconButton :icon="Copy" :label="t('blocks.copyFiltered')" :disabled="!found.length" @click="copyText(found.map((l) => l.text.trimEnd()).join('\n'))" />
      <IconButton :icon="X" :label="t('common.close')" @click="emit('close')" />
    </header>
    <ul class="min-h-0 flex-1 overflow-y-auto py-1 font-mono text-xs">
      <li v-for="l in found.slice(0, SHOWN)" :key="l.row">
        <button type="button" class="block w-full whitespace-pre-wrap break-all px-3 py-0.5 text-left hover:bg-hover focus-visible:-outline-offset-2" @click="emit('row', l.row)">{{ l.text.trimEnd() }}</button>
      </li>
      <li v-if="!found.length" class="px-3 py-2 font-sans text-muted">{{ t(pattern ? "sidebar.nothing" : "blocks.badPattern") }}</li>
      <li v-else-if="found.length > SHOWN" class="px-3 py-2 font-sans text-muted">{{ t("terminal.pasteMore", { n: found.length - SHOWN }) }}</li>
    </ul>
  </section>
</template>
