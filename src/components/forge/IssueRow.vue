<script setup lang="ts">
import { CircleCheck, CircleDot, MessageSquare } from "@lucide/vue";
import { useI18n } from "vue-i18n";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { IssueSummary } from "@/ipc/bindings/IssueSummary";
import { openIssue } from "@/lib/forge/projects";
import { formatDate } from "@/lib/format";
import { timeAgo } from "@/lib/observe/explore-rows";
import { vTip } from "@/lib/tooltip";

defineProps<{ issue: IssueSummary; account: ForgeAccount }>();
const { t } = useI18n();
</script>
<template>
  <li class="border-b border-line">
    <button type="button" class="flex w-full items-start gap-3 rounded-sm px-1.5 py-2 text-left hover:bg-hover focus-visible:-outline-offset-2" @click="openIssue(account.id, issue.reference, issue.title)">
      <component :is="issue.closed ? CircleCheck : CircleDot" :size="14" class="mt-0.5 shrink-0 text-muted" aria-hidden="true" />
      <span class="min-w-0 flex-1">
        <span class="block truncate font-semibold">{{ issue.title }}</span>
        <span class="block truncate text-xs text-muted"><span class="font-mono">{{ issue.reference.project }}#{{ issue.reference.number }}</span> · {{ issue.author.name || issue.author.username }}<template v-if="issue.labels.length"> · {{ issue.labels.map((l) => l.name).join(", ") }}</template></span>
      </span>
      <span v-if="issue.comments" class="flex shrink-0 items-center gap-1 text-xs tabular-nums text-muted"><MessageSquare :size="13" aria-hidden="true" /><span class="sr-only">{{ t("forge.pull.comments") }}</span>{{ issue.comments }}</span>
      <time v-tip="{ text: formatDate(issue.updatedAt) }" class="w-20 shrink-0 text-right text-xs text-muted" :datetime="new Date(issue.updatedAt).toISOString()">{{ timeAgo(issue.updatedAt) }}</time>
    </button>
  </li>
</template>
