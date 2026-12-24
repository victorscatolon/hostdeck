<script setup lang="ts">
import { Bookmark, Copy } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import { formatDuration, type Block, type BlockTracker } from "@/lib/blocks";

const props = defineProps<{ tracker: BlockTracker; stamp: number }>();
const emit = defineEmits<{ scroll: [block: Block]; output: [block: Block] }>();
const { t } = useI18n();
const search = ref("");
const onlyMarked = ref(false);
const onlyFailed = ref(false);
// Copies: the blocks themselves are not reactive, and `stamp` says when they changed.
const all = computed(() => (props.stamp >= 0 ? props.tracker.blocks.map((block) => ({ block, ...block })).reverse() : []));
const list = computed(() => {
  const text = search.value.trim().toLowerCase();
  return all.value.filter((b) => (!text || b.command.toLowerCase().includes(text)) && (!onlyMarked.value || b.bookmarked) && (!onlyFailed.value || b.exitCode));
});
</script>
<template>
  <div class="flex h-full flex-col">
    <UiEmpty v-if="!all.length" small :title="t('blocks.empty')" :body="t('blocks.emptyBody')" />
    <template v-else>
      <div class="p-1.5 pb-1"><input v-model="search" type="text" class="field" :placeholder="t('terminal.historySearch')" :aria-label="t('terminal.historySearch')" /></div>
      <div class="flex gap-1 px-1.5 pb-1.5">
        <button type="button" class="chip" :aria-pressed="onlyMarked" @click="onlyMarked = !onlyMarked">{{ t("blocks.marked") }}</button>
        <button type="button" class="chip" :aria-pressed="onlyFailed" @click="onlyFailed = !onlyFailed">{{ t("blocks.failed") }}</button>
      </div>
      <ul class="min-h-0 flex-1 overflow-y-auto border-t border-line">
        <li v-for="b in list" :key="b.id" class="group flex items-start border-b border-line pr-1 hover:bg-hover">
          <button type="button" class="min-w-0 flex-1 px-2.5 py-1.5 text-left focus-visible:-outline-offset-2" :title="b.command" @click="emit('scroll', b.block)">
            <span class="line-clamp-2 whitespace-pre-wrap break-all font-mono text-xs">{{ b.command || t("blocks.unknown") }}</span>
            <span class="mt-0.5 block text-2xs" :class="b.exitCode ? 'text-danger' : 'text-muted'">
              {{ b.finishedAt === null ? t("blocks.running") : (b.exitCode ? `${t("blocks.exit", { code: b.exitCode })} · ` : "") + formatDuration(b.finishedAt - b.startedAt) }}
            </span>
          </button>
          <span class="mt-1 flex shrink-0">
            <IconButton class="opacity-0 focus-visible:opacity-100 group-hover:opacity-100" :icon="Copy" :size="13" :label="t('blocks.copyOutput')" @click="emit('output', b.block)" />
            <IconButton :icon="Bookmark" :size="13" :label="t(b.bookmarked ? 'blocks.unbookmark' : 'blocks.bookmark')" :on="b.bookmarked" @click="tracker.toggleBookmark(b.block)" />
          </span>
        </li>
      </ul>
      <p v-if="!list.length" class="px-3 py-4 text-muted">{{ t("sidebar.nothing") }}</p>
    </template>
  </div>
</template>
