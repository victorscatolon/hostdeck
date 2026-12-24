<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { ObsidianIssue } from "@/ipc/bindings/ObsidianIssue";
import { formatBytes } from "@/lib/format";
/** What was left out, changed or lost, grouped by reason. */
const props = defineProps<{ issues: ObsidianIssue[]; more: number }>();
const { t } = useI18n();
const LIMIT = 100 * 1024 * 1024;
const groups = computed(() => {
  const map = new Map<ObsidianIssue["kind"], ObsidianIssue[]>();
  for (const issue of props.issues) map.set(issue.kind, [...(map.get(issue.kind) ?? []), issue]);
  return [...map].map(([kind, items]) => ({ kind, items }));
});
function detail(issue: ObsidianIssue): string {
  if (issue.detail === "contentPending") return t("notes.transfer.issues.contentPending");
  return issue.kind === "tooLarge" && issue.detail ? formatBytes(Number(issue.detail)) : issue.detail;
}
</script>
<template>
  <section v-if="issues.length">
    <h3 class="mb-1 text-xs font-medium text-muted">{{ t("notes.transfer.issues.title") }}</h3>
    <div class="rounded-md border border-line">
      <details v-for="g in groups" :key="g.kind" class="border-b border-line last:border-0">
        <summary class="cursor-pointer px-2.5 py-1.5 hover:bg-hover">
          <span class="font-semibold">{{ t(`notes.transfer.issues.${g.kind}.title`) }}</span>
          <span class="ml-2 tabular-nums text-muted">{{ g.items.length }}</span>
        </summary>
        <p class="px-2.5 pb-1 text-muted">{{ t(`notes.transfer.issues.${g.kind}.body`, { limit: formatBytes(LIMIT) }) }}</p>
        <ul class="selectable max-h-40 overflow-y-auto px-2.5 pb-2 text-xs">
          <li v-for="(i, at) in g.items" :key="at" class="[overflow-wrap:anywhere]">
            <span class="font-mono">{{ i.path || "/" }}</span><span v-if="i.detail" class="text-muted">: {{ detail(i) }}</span>
          </li>
        </ul>
      </details>
    </div>
    <p v-if="more" class="mt-1 text-xs text-muted">{{ t("notes.transfer.issues.more", { n: more }, more) }}</p>
  </section>
</template>
