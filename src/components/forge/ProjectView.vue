<script setup lang="ts">
import { ArrowLeft, ExternalLink, Plus } from "@lucide/vue";
import { computed, ref, shallowRef, useTemplateRef } from "vue";
import { useI18n } from "vue-i18n";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { ForgeCapabilities } from "@/ipc/bindings/ForgeCapabilities";
import type { ForgeProject } from "@/ipc/bindings/ForgeProject";
import type { PipelineSummary } from "@/ipc/bindings/PipelineSummary";
import { forgeCapabilities } from "@/ipc/commands";
import { openWeb } from "@/lib/observe/explore-query";
import { useUi } from "@/stores/ui";
import BranchList from "./BranchList.vue";
import IssueList from "./IssueList.vue";
import PipelineList from "./PipelineList.vue";
import PipelineView from "./PipelineView.vue";
import PullList from "./PullList.vue";

/** One project, with everything it has. Use a `key`: neither the account nor the project changes. */
const props = defineProps<{ account: ForgeAccount; project: ForgeProject; visible: boolean }>();
const emit = defineEmits<{ back: [] }>();
const { t } = useI18n();
const ui = useUi();
type Part = "pulls" | "issues" | "pipelines" | "branches";
const part = ref<Part>("pulls");
const parts = computed(() => (["pulls", "issues", "pipelines", "branches"] as const).map((id) => ({ id, label: t(`forge.project.${id}`) })));
const pipeline = shallowRef<PipelineSummary | null>(null);
const able = ref<ForgeCapabilities | null>(null);
forgeCapabilities(props.account.kind).then((c) => (able.value = c), () => undefined);
const list = useTemplateRef<{ refresh: () => unknown }>("list");
defineExpose({ refresh: () => list.value?.refresh() });
</script>
<template>
  <div class="mb-3 flex items-center gap-2">
    <IconButton :icon="ArrowLeft" :label="t('forge.project.back')" @click="emit('back')" />
    <h2 class="selectable min-w-0 flex-1 truncate font-mono font-semibold">{{ project.path }}</h2>
    <button type="button" class="btn" @click="ui.open('forgeIssueNew', { account, project: project.path })"><Plus :size="14" aria-hidden="true" />{{ t("forge.newIssue.open") }}</button>
    <button type="button" class="btn" @click="ui.open('forgePullNew', { account, project: project.path })"><Plus :size="14" aria-hidden="true" />{{ t("forge.newPull.open") }}</button>
    <IconButton :icon="ExternalLink" :size="14" :label="t('forge.openInBrowser')" @click="openWeb(project.url)" />
  </div>
  <SegmentedTabs v-model="part" class="mb-3" :items="parts" :label="t('forge.project.parts')" />
  <PullList v-if="part === 'pulls'" ref="list" :account="account" :project="project.path" :visible="visible" />
  <IssueList v-else-if="part === 'issues'" ref="list" :account="account" :project="project.path" :visible="visible" />
  <BranchList v-else-if="part === 'branches'" ref="list" :account="account" :project="project" :visible="visible" />
  <template v-else-if="pipeline">
    <button type="button" class="btn mb-3" @click="pipeline = null"><ArrowLeft :size="14" aria-hidden="true" />{{ t("forge.project.allPipelines") }}</button>
    <div class="@container h-[60vh] min-h-72 border-t border-line"><PipelineView :account-id="account.id" :pipeline="pipeline.reference" :visible="visible" :able="able" /></div>
  </template>
  <PipelineList v-else ref="list" :account="account" :project="project.path" :visible="visible" @open="(p) => (pipeline = p)" />
</template>
