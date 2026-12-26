<script setup lang="ts">
import { ExternalLink, RefreshCw } from "@lucide/vue";
import { computed, ref, useTemplateRef, onBeforeUnmount } from "vue";
import { useI18n } from "vue-i18n";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import AccountState from "@/components/forge/AccountState.vue";
import PipelineView from "@/components/forge/PipelineView.vue";
import RunMark from "@/components/forge/RunMark.vue";
import ThreadView from "@/components/forge/ThreadView.vue";
import MarkdownView from "@/components/notes/editor/MarkdownView.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import { forgePull, forgeThreads } from "@/ipc/commands";
import { useLoad } from "@/lib/forge/load";
import { isMoving, numberOf } from "@/lib/forge/pulls";
import type { PaneSpec } from "@/lib/layout";
import { openWeb } from "@/lib/observe/explore-query";
import { timeAgo } from "@/lib/observe/explore-rows";
import { useDocumentVisible, useRefreshClock } from "@/lib/observe/refresh";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "pull" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const entities = useEntities();
const account = computed(() => entities.lists.forgeAccount.find((a) => a.id === props.pane.accountId));
const reference = computed(() => ({ project: props.pane.project, number: props.pane.number }));
const { data, error, at, busy, load } = useLoad(async (connect, opId, alsoOp) => {
  const [detail, threads] = await Promise.all([forgePull(props.pane.accountId, reference.value, connect, opId), forgeThreads(props.pane.accountId, reference.value, connect, alsoOp())]);
  return { detail, threads };
});
void load();
const detail = computed(() => data.value?.detail);
const windowVisible = useDocumentVisible();
const shown = computed(() => props.visible && windowVisible.value);
useRefreshClock(computed(() => (isMoving(detail.value?.summary.pipeline) ? 15 : 60)), shown, () => void load(true));

const pull = computed(() => detail.value?.summary);
type View = "talk" | "pipeline";
const view = ref<View>("talk");
const views = computed(() => [
  { id: "talk" as const, label: t("forge.detail.talk"), mark: pull.value?.comments },
  ...(detail.value?.pipeline ? [{ id: "pipeline" as const, label: t("forge.detail.pipeline") }] : []),
]);
const current = computed({ get: () => (detail.value?.pipeline ? view.value : "talk"), set: (v: View) => (view.value = v) });
/** Also what the service wrote by itself, such as "added 2 commits". */
const history = ref(false);
const threads = computed(() => (data.value?.threads ?? []).filter((x) => history.value || x.comments.some((c) => !c.system)));

const head = useTemplateRef<HTMLElement>("head");
const unregister = useTabs().register(props.leafId, { focus: () => head.value?.focus() });
onBeforeUnmount(unregister);
</script>
<template>
  <UiEmpty v-if="!account" fill :title="t('forge.account.missing')" :body="t('forge.account.missingBody')" />
  <div v-else class="@container flex h-full min-h-0 flex-col">
    <div v-if="error" class="px-4 pt-3"><AccountState :account="account" :error="error" :at="data && at" :busy="busy" @retry="load()" /></div>
    <p v-if="!detail || !pull" class="flex items-center gap-2 p-4 text-muted"><template v-if="busy"><UiSpinner />{{ t("common.loading") }}</template></p>
    <template v-else>
      <header class="border-b border-line px-4 py-3">
        <div class="flex items-start gap-2">
          <h1 ref="head" tabindex="-1" class="selectable min-w-0 flex-1 text-lg font-semibold outline-none [overflow-wrap:anywhere]">{{ pull.title }} <span class="font-normal text-muted">{{ numberOf(account.kind, pull.reference.number) }}</span></h1>
          <IconButton :icon="RefreshCw" :size="14" :label="t('forge.refresh')" @click="load()" />
          <IconButton :icon="ExternalLink" :size="14" :label="t('forge.openInBrowser')" @click="openWeb(pull.url)" />
        </div>
        <p class="mt-1 text-xs text-muted">{{ t(pull.draft ? "forge.pull.draft" : `forge.state.${pull.state}`) }} · {{ pull.author.name || pull.author.username }} · {{ timeAgo(pull.createdAt) }} · <span class="font-mono [overflow-wrap:anywhere]">{{ pull.sourceBranch }} → {{ pull.targetBranch }}</span></p>
        <div class="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 text-xs">
          <RunMark v-if="pull.pipeline" :state="pull.pipeline" text />
          <span v-if="detail.approvalsRequired || detail.approvedBy.length">{{ detail.approvalsLeft ? t("forge.detail.approvalsLeft", { n: detail.approvalsLeft }, detail.approvalsLeft) : t("forge.detail.approved") }}</span>
          <span v-for="r in pull.reviewers" :key="r.user.username"><span class="font-medium">{{ r.user.name || r.user.username }}</span>: {{ t(`forge.review.${r.state}`) }}</span>
        </div>
        <p v-if="pull.state === 'open'" class="mt-2 text-xs" :class="detail.blockers.length ? 'text-muted' : 'text-accent'">{{ detail.blockers.length ? t("forge.detail.blocked", { why: detail.blockers.map((b) => t(`forge.blocker.${b}`)).join(", ") }) : t("forge.detail.mergeable") }}</p>
      </header>
      <div class="flex shrink-0 items-center gap-3 border-b border-line px-3 py-1.5">
        <SegmentedTabs v-model="current" :items="views" :label="t('forge.detail.parts')" />
        <UiCheck v-if="current === 'talk'" v-model="history" class="ml-auto text-xs text-muted" :label="t('forge.detail.history')" />
      </div>
      <div v-if="current === 'talk'" class="min-h-0 flex-1 overflow-y-auto px-4 py-3">
        <MarkdownView v-if="detail.body.trim()" class="selectable" :body="detail.body" :note-id="null" notebook-id="" compact embedded />
        <p v-else class="text-muted">{{ t("forge.detail.noBody") }}</p>
        <ul class="mt-4 border-t border-line pt-2"><ThreadView v-for="x in threads" :key="x.id" :thread="x" /></ul>
      </div>
      <div v-else-if="detail.pipeline" class="min-h-0 flex-1"><PipelineView :account-id="account.id" :pipeline="detail.pipeline" :visible="shown" /></div>
    </template>
  </div>
</template>
