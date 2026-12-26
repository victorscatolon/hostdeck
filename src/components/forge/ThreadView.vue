<script setup lang="ts">
import { CircleCheck } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import MarkdownView from "@/components/notes/editor/MarkdownView.vue";
import type { PullThread } from "@/ipc/bindings/PullThread";
import { initials } from "@/lib/forge/pulls";
import { timeAgo } from "@/lib/observe/explore-rows";

/** A conversation. The text is written by others: it is drawn as Markdown, never as HTML. */
const props = defineProps<{ thread: PullThread }>();
const { t } = useI18n();
const system = computed(() => props.thread.comments.every((c) => c.system));
const open = ref(!props.thread.resolved);
const place = computed(() => {
  const at = props.thread.place;
  const line = at?.newLine ?? at?.oldLine;
  return at && (line ? `${at.path}:${line}` : at.path);
});
</script>
<template>
  <li v-if="system" class="py-1.5 text-xs text-muted">
    <p v-for="c in thread.comments" :key="c.id" class="[overflow-wrap:anywhere]"><span class="font-medium">{{ c.author.name || c.author.username }}</span> {{ c.body }} · {{ timeAgo(c.createdAt) }}</p>
  </li>
  <li v-else class="my-2 rounded-md border border-line bg-raised">
    <button v-if="thread.resolvable" type="button" class="flex w-full items-center gap-2 px-3 py-1.5 text-left text-xs text-muted hover:bg-hover" :aria-expanded="open" @click="open = !open">
      <span class="min-w-0 flex-1 truncate font-mono">{{ place ?? t("forge.thread.general") }}</span>
      <span class="flex shrink-0 items-center gap-1" :class="!thread.resolved && 'font-medium text-text'"><CircleCheck v-if="thread.resolved" :size="13" class="text-accent" aria-hidden="true" />{{ t(thread.resolved ? "forge.thread.resolved" : "forge.thread.open") }}</span>
    </button>
    <template v-if="open">
      <article v-for="c in thread.comments" :key="c.id" class="flex gap-2.5 border-t border-line px-3 py-2.5 first:border-t-0">
        <span class="grid size-6 shrink-0 place-items-center rounded-full bg-hover text-2xs font-semibold" aria-hidden="true">{{ initials(c.author.name || c.author.username) }}</span>
        <div class="min-w-0 flex-1">
          <p class="text-xs text-muted"><span class="font-semibold text-text">{{ c.author.name || c.author.username }}</span> · {{ timeAgo(c.createdAt) }}<template v-if="c.edited"> · {{ t("forge.thread.edited") }}</template></p>
          <MarkdownView class="selectable" :body="c.body" :note-id="null" notebook-id="" compact embedded />
        </div>
      </article>
    </template>
  </li>
</template>
