<script setup lang="ts">
import { useI18n } from "vue-i18n";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { PipelineSummary } from "@/ipc/bindings/PipelineSummary";
import { forgePipelines } from "@/ipc/commands";
import { usePages } from "@/lib/forge/pages";
import { timeAgo } from "@/lib/observe/explore-rows";
import PagedList from "./PagedList.vue";
import RunMark from "./RunMark.vue";

/** The last pipelines of a project. Use a `key`: neither the account nor the project changes. */
const props = defineProps<{ account: ForgeAccount; project: string; visible: boolean }>();
const emit = defineEmits<{ open: [pipeline: PipelineSummary] }>();
const { t } = useI18n();
const { items, error, at, busy, refresh } = usePages(async (_cursor, connect, opId) => ({ items: await forgePipelines(props.account.id, props.project, connect, opId), next: null }), { fields: [], typed: [], visible: () => props.visible });
defineExpose({ refresh });
</script>
<template>
  <PagedList :account="account" :error="error" :at="items && at" :busy="busy" :count="items?.length ?? null" :empty="t('forge.project.noPipelines')" @retry="refresh">
    <li v-for="p in items" :key="p.reference.id" class="border-b border-line">
      <button type="button" class="flex w-full items-center gap-3 rounded-sm px-1.5 py-2 text-left hover:bg-hover focus-visible:-outline-offset-2" @click="emit('open', p)">
        <span class="w-24 shrink-0 text-xs"><RunMark :state="p.state" text /></span>
        <span class="min-w-0 flex-1"><span v-if="p.title" class="block truncate font-semibold">{{ p.title }}</span><span class="block truncate font-mono text-xs text-muted">{{ p.branch }} · {{ p.sha.slice(0, 8) }}</span></span>
        <span class="shrink-0 text-xs text-muted">{{ timeAgo(p.createdAt) }}</span>
      </button>
    </li>
  </PagedList>
</template>
