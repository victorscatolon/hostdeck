<script setup lang="ts">
import { MessageSquare, TriangleAlert } from "@lucide/vue";
import { useI18n } from "vue-i18n";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { PullSummary } from "@/ipc/bindings/PullSummary";
import { numberOf, openPullOf } from "@/lib/forge/pulls";
import { formatDate } from "@/lib/format";
import { timeAgo } from "@/lib/observe/explore-rows";
import { vTip } from "@/lib/tooltip";
import RunMark from "./RunMark.vue";

defineProps<{ pull: PullSummary; account: ForgeAccount; /** With several accounts, says which one. */ named?: boolean }>();
const { t } = useI18n();
</script>
<template>
  <li class="border-b border-line">
    <button type="button" class="group flex w-full items-start gap-3 rounded-sm px-1.5 py-2 text-left hover:bg-hover focus-visible:-outline-offset-2" @click="openPullOf(account.id, pull)">
      <span class="mt-0.5 w-3.5 shrink-0"><RunMark v-if="pull.pipeline" :state="pull.pipeline" /></span>
      <span class="min-w-0 flex-1">
        <span class="flex items-baseline gap-2"><span class="min-w-0 truncate font-semibold">{{ pull.title }}</span><span v-if="pull.draft" class="shrink-0 text-xs text-muted">{{ t("forge.pull.draft") }}</span></span>
        <span class="block truncate text-xs text-muted"><template v-if="named">{{ account.name }} · </template><span class="font-mono">{{ pull.reference.project }}{{ numberOf(account.kind, pull.reference.number) }}</span> · {{ pull.author.name || pull.author.username }}</span>
      </span>
      <span v-if="pull.conflicts" class="flex shrink-0 items-center gap-1 text-xs text-danger"><TriangleAlert :size="13" aria-hidden="true" />{{ t("forge.pull.conflicts") }}</span>
      <span v-if="pull.comments" class="flex shrink-0 items-center gap-1 text-xs tabular-nums text-muted"><MessageSquare :size="13" aria-hidden="true" /><span class="sr-only">{{ t("forge.pull.comments") }}</span>{{ pull.comments }}</span>
      <time v-tip="{ text: formatDate(pull.updatedAt) }" class="w-20 shrink-0 text-right text-xs text-muted" :datetime="new Date(pull.updatedAt).toISOString()">{{ timeAgo(pull.updatedAt) }}</time>
    </button>
  </li>
</template>
