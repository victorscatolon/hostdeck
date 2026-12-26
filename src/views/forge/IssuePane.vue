<script setup lang="ts">
import { ExternalLink, RefreshCw } from "@lucide/vue";
import { computed, onBeforeUnmount, ref, useTemplateRef } from "vue";
import { useI18n } from "vue-i18n";
import PickList from "@/components/boards/PickList.vue";
import AccountState from "@/components/forge/AccountState.vue";
import ActionError from "@/components/forge/ActionError.vue";
import CommentBox from "@/components/forge/CommentBox.vue";
import ThreadView from "@/components/forge/ThreadView.vue";
import MarkdownView from "@/components/notes/editor/MarkdownView.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { IssueAction } from "@/ipc/bindings/IssueAction";
import type { NamedItem } from "@/ipc/bindings/NamedItem";
import type { PullAction } from "@/ipc/bindings/PullAction";
import { forgeActOnIssue, forgeIssue, forgeIssueThreads, forgeProject } from "@/ipc/commands";
import { useDrafts } from "@/lib/forge/drafts";
import { useLoad } from "@/lib/forge/load";
import { changeOf, labelItem, personItem, searchLabels, searchPeople } from "@/lib/forge/projects";
import { newId, type PaneSpec } from "@/lib/layout";
import { openWeb } from "@/lib/observe/explore-query";
import { timeAgo } from "@/lib/observe/explore-rows";
import { useDocumentVisible, useRefreshClock } from "@/lib/observe/refresh";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import { useForge } from "@/stores/forge";
import { useTabs } from "@/stores/tabs";

const props = defineProps<{ leafId: string; pane: Extract<PaneSpec, { kind: "issue" }>; visible: boolean; active: boolean }>();
const { t } = useI18n();
const entities = useEntities();
const forge = useForge();
const account = computed(() => entities.lists.forgeAccount.find((a) => a.id === props.pane.accountId));
const { accountId, project, number } = props.pane;
const reference = { project, number };
const { data, error, at, busy, load } = useLoad(async (connect, opId, alsoOp) => {
  const [detail, threads] = await Promise.all([forgeIssue(accountId, reference, connect, opId), forgeIssueThreads(accountId, reference, connect, alsoOp())]);
  return { detail, threads };
});
void load();
const issue = computed(() => data.value?.detail.summary);
/** Done or not, everything is read again: after a silence, only that tells what happened. */
async function act(action: IssueAction) {
  try {
    await forgeActOnIssue(accountId, reference, action, newId());
  } finally {
    await load();
    void forge.ask(accountId, false);
  }
}
/** There is nothing to resolve in an issue. */
const answer = async (action: PullAction) => (action.type === "reply" ? act(action) : undefined);
const acting = useSubmit();
const run = (action: IssueAction) => void acting.submit(() => act(action));

/** Asked for only when the list opens. */
let known: Promise<{ name: string }[]> | null = null;
async function loadLabels(text: string, opId: string) {
  known ??= forgeProject(accountId, project, true, opId).then((p) => p.labels);
  try {
    const labels = await known;
    return await searchLabels(() => labels)(text);
  } catch (e) {
    known = null;
    throw e;
  }
}
const loadPeople = searchPeople(accountId, project);
const labels = computed({ get: () => issue.value?.labels.map(labelItem) ?? [], set: (after: NamedItem[]) => run({ type: "labels", ...changeOf(labels.value, after) }) });
const people = computed({ get: () => issue.value?.assignees.map(personItem) ?? [], set: (after: NamedItem[]) => run({ type: "assignees", ...changeOf(people.value, after) }) });

const { drafts, comment, mayLeave } = useDrafts();
const history = ref(false);
const threads = computed(() => (data.value?.threads ?? []).filter((x) => history.value || x.comments.some((c) => !c.system)));
const hasHistory = computed(() => (data.value?.threads ?? []).some((x) => x.comments.every((c) => c.system)));
const windowVisible = useDocumentVisible();
useRefreshClock(ref(60), computed(() => props.visible && windowVisible.value), () => void load(true));

const head = useTemplateRef<HTMLElement>("head");
const unregister = useTabs().register(props.leafId, { focus: () => head.value?.focus(), canClose: mayLeave });
onBeforeUnmount(unregister);
</script>
<template>
  <UiEmpty v-if="!account" fill :title="t('forge.account.missing')" :body="t('forge.account.missingBody')" />
  <div v-else class="flex h-full min-h-0 flex-col">
    <div v-if="error" class="px-4 pt-3"><AccountState :account="account" :error="error" :at="data && at" :busy="busy" @retry="load()" /></div>
    <p v-if="!data || !issue" class="flex items-center gap-2 p-4 text-muted"><template v-if="busy"><UiSpinner />{{ t("common.loading") }}</template></p>
    <template v-else>
      <header class="border-b border-line px-4 py-3">
        <div class="flex items-start gap-2">
          <h1 ref="head" tabindex="-1" class="selectable min-w-0 flex-1 text-lg font-semibold outline-none [overflow-wrap:anywhere]">{{ issue.title }} <span class="font-normal text-muted">#{{ issue.reference.number }}</span></h1>
          <IconButton :icon="RefreshCw" :size="14" :label="t('forge.refresh')" @click="load()" />
          <IconButton :icon="ExternalLink" :size="14" :label="t('forge.openInBrowser')" @click="openWeb(issue.url)" />
        </div>
        <p class="mt-1 text-xs text-muted">{{ t(issue.closed ? "forge.issue.closed" : "forge.issue.open") }} · {{ issue.author.name || issue.author.username }} · {{ timeAgo(issue.createdAt) }} · <span class="font-mono [overflow-wrap:anywhere]">{{ issue.reference.project }}</span></p>
        <div class="mt-3 grid max-w-160 grid-cols-2 gap-x-4 gap-y-3">
          <UiField v-slot="{ id }" :label="t('forge.issue.assignees')"><PickList :id="id" v-model="people" many :label="t('forge.issue.assignees')" :placeholder="t('forge.issue.nobody')" :load="loadPeople" :disabled="acting.busy.value" /></UiField>
          <UiField v-slot="{ id }" :label="t('forge.issue.labels')"><PickList :id="id" v-model="labels" many :label="t('forge.issue.labels')" :placeholder="t('forge.issue.noLabels')" :load="loadLabels" :disabled="acting.busy.value" /></UiField>
        </div>
        <div class="mt-3 flex items-center gap-2"><button type="button" class="btn" :disabled="acting.busy.value" @click="run({ type: 'setOpen', open: issue.closed })"><UiSpinner v-if="acting.busy.value" :size="12" />{{ t(issue.closed ? "forge.issue.reopen" : "forge.issue.close") }}</button></div>
        <ActionError v-if="acting.error.value" class="mt-2" :error="acting.error.value" />
      </header>
      <div class="min-h-0 flex-1 overflow-y-auto px-4 py-3">
        <MarkdownView v-if="data.detail.body.trim()" class="selectable" :body="data.detail.body" :note-id="null" notebook-id="" compact embedded />
        <p v-else class="text-muted">{{ t("forge.detail.noBody") }}</p>
        <UiCheck v-if="hasHistory" v-model="history" class="mt-4 text-xs text-muted" :label="t('forge.detail.history')" />
        <ul class="mt-3 border-t border-line pt-2"><ThreadView v-for="x in threads" :key="x.id" v-model:draft="drafts[x.id]" :thread="x" :can-resolve="false" :act="answer" /></ul>
        <CommentBox v-model="comment" class="mt-3" :label="t('forge.thread.newComment')" :button="t('forge.thread.comment')" :send="(body) => act({ type: 'comment', body })" />
      </div>
    </template>
  </div>
</template>
