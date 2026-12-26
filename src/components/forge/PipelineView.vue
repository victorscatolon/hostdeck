<script setup lang="ts">
import { ArrowLeft, ExternalLink, Play, RotateCcw, Square } from "@lucide/vue";
import { computed, nextTick, ref, shallowRef, useTemplateRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ForgeCapabilities } from "@/ipc/bindings/ForgeCapabilities";
import type { JobAction } from "@/ipc/bindings/JobAction";
import type { PipelineJob } from "@/ipc/bindings/PipelineJob";
import type { PipelineRef } from "@/ipc/bindings/PipelineRef";
import { forgeJobLog, forgePipeline, forgeRunJob } from "@/ipc/commands";
import { useLoad } from "@/lib/forge/load";
import { isMoving } from "@/lib/forge/pulls";
import { formatDuration } from "@/lib/format";
import { newId } from "@/lib/layout";
import { openWeb } from "@/lib/observe/explore-query";
import { useRefreshClock } from "@/lib/observe/refresh";
import { useSubmit } from "@/lib/use-form";
import { useUi } from "@/stores/ui";
import ActionError from "./ActionError.vue";
import RunMark from "./RunMark.vue";

const props = defineProps<{ accountId: string; pipeline: PipelineRef; visible: boolean; able: ForgeCapabilities | null }>();
const emit = defineEmits<{ changed: [] }>();
const { t } = useI18n();
const ui = useUi();
/** Pipelines started by this one, opened from the outside in. */
const trail = shallowRef<PipelineRef[]>([]);
const reference = computed(() => trail.value.at(-1) ?? props.pipeline);
const jobList = useTemplateRef<HTMLElement>("jobList");
const run = useLoad((connect, opId) => forgePipeline(props.accountId, reference.value, connect, opId));
const jobId = ref<string | null>(null);
const log = useLoad((connect, opId) => forgeJobLog(props.accountId, reference.value.project, jobId.value!, connect, opId));
const { data, error, busy } = run;
const { data: logData, error: logError, busy: logBusy } = log;
const job = computed(() => data.value?.stages.flatMap((s) => s.jobs).find((j) => j.id === jobId.value));

watch(() => [props.accountId, reference.value.project, reference.value.id].join("\n"), () => {
  jobId.value = null;
  log.reset();
  run.reset();
  void run.load().then(showFailure);
}, { immediate: true });
/** Why it failed is what most people come for. */
async function showFailure() {
  const failed = data.value?.stages.flatMap((s) => s.jobs).find((j) => j.state === "failed" && !j.allowFailure && !j.child);
  if (!failed || jobId.value) return;
  pick(failed);
  await nextTick();
  jobList.value?.querySelector("[aria-pressed=true]")?.scrollIntoView({ block: "nearest" });
}
function pick(j: PipelineJob) {
  if (j.child) return void (trail.value = [...trail.value, j.child]);
  jobId.value = j.id;
  log.reset();
  void log.load();
}
const acting = useSubmit();
const JOB_ICONS = { retry: RotateCcw, start: Play, cancel: Square };
const jobAction = computed<JobAction | null>(() => {
  const state = job.value?.state;
  if (!job.value || !state || state === "skipped") return null;
  if (isMoving(state)) return props.able?.cancelJobs ? "cancel" : null;
  if (state === "manual") return props.able?.manualJobs ? "start" : null;
  // What another service ran can only be seen in its own page.
  return job.value.id.includes(":") ? null : "retry";
});
const act = (action: JobAction, { id, name, state }: PipelineJob) =>
  void acting.submit(async () => {
    const from = reference.value;
    // A job may be a deploy, and the service does not tell which ones are. Only running again what failed goes ahead.
    const ask = action !== "retry" || state === "success";
    if (ask && !(await ui.confirm({ title: t(`forge.pipeline.${action}Title`, { name }), body: t(`forge.pipeline.${action}Body`), confirmLabel: t(`forge.pipeline.${action}`), danger: action === "cancel" }))) return;
    try {
      await forgeRunJob(props.accountId, from.project, id, action, newId());
    } finally {
      if (reference.value === from) await run.load();
      emit("changed");
    }
    // Trying again creates another job with the same name.
    const again = data.value?.stages.flatMap((s) => s.jobs).find((j) => j.name === name);
    if (again && jobId.value === id && reference.value === from) pick(again);
  });
const moving = computed(() => isMoving(data.value?.state));
useRefreshClock(ref(15), computed(() => props.visible && moving.value), () => {
  void run.load(true);
  if (job.value && isMoving(job.value.state)) void log.load(true);
});
// The end of the log comes together with the end of the job.
watch(() => job.value?.state, (now, before) => before && isMoving(before) && !isMoving(now) && void log.load(true));

const box = useTemplateRef<HTMLElement>("box");
/** Follows the end while the user is there. */
watch(logData, async (_, before) => {
  const el = box.value;
  const atEnd = !before || !el || el.scrollHeight - el.scrollTop - el.clientHeight < 40;
  await nextTick();
  if (atEnd) box.value?.scrollTo({ top: box.value.scrollHeight });
});
</script>
<template>
  <UiError v-if="error && !data" :error="error" :on-retry="() => run.load()" />
  <p v-else-if="!data" role="status" class="flex items-center gap-2 p-4 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
  <div v-else class="flex h-full min-h-0 flex-col">
    <header class="flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-line px-4 py-2">
      <IconButton v-if="trail.length" :icon="ArrowLeft" :size="14" :label="t('forge.pipeline.back')" @click="trail = trail.slice(0, -1)" />
      <RunMark :state="data.state" text />
      <span class="font-mono text-xs text-muted">#{{ data.reference.id }} · {{ data.sha.slice(0, 8) }}</span>
      <span v-if="data.durationSecs" class="text-xs text-muted">{{ formatDuration(data.durationSecs * 1000) }}</span>
      <span v-if="error" role="status" class="text-xs text-danger">{{ t("forge.pipeline.stale") }}</span>
      <UiSpinner v-if="busy" :size="12" />
      <IconButton class="ml-auto" :icon="ExternalLink" :size="14" :label="t('forge.openInBrowser')" @click="openWeb(data.url)" />
    </header>
    <div class="flex min-h-0 flex-1 flex-col @2xl:flex-row">
      <nav ref="jobList" class="max-h-[40%] shrink-0 overflow-y-auto border-b border-line px-2 py-2 @2xl:max-h-none @2xl:w-64 @2xl:border-b-0 @2xl:border-r" :aria-label="t('forge.pipeline.jobs')">
        <section v-for="s in data.stages" :key="s.name" class="mb-3" :aria-label="s.name">
          <h3 class="flex items-center gap-1.5 px-2 pb-1 text-xs font-medium text-muted"><RunMark :state="s.state" />{{ s.name }}</h3>
          <button v-for="j in s.jobs" :key="j.id" type="button" class="flex min-h-7 w-full items-center gap-2 rounded-sm px-2 text-left hover:bg-hover" :class="j.id === jobId && 'bg-accent-soft'" :aria-pressed="j.id === jobId" @click="pick(j)">
            <RunMark :state="j.state" /><span class="min-w-0 flex-1 truncate">{{ j.name }}</span>
            <span v-if="j.child" class="shrink-0 text-xs text-muted">{{ t("forge.pipeline.child") }}</span>
            <span v-else-if="j.durationSecs" class="shrink-0 text-xs tabular-nums text-muted">{{ formatDuration(j.durationSecs * 1000) }}</span>
          </button>
        </section>
      </nav>
      <div class="flex min-h-0 min-w-0 flex-1 flex-col">
        <div v-if="job" class="flex flex-wrap items-center gap-3 border-b border-line px-4 py-1.5">
          <RunMark :state="job.state" text /><span class="min-w-0 flex-1 truncate font-medium">{{ job.name }}</span>
          <button v-if="jobAction" type="button" class="btn" :disabled="acting.busy.value" @click="act(jobAction, job)"><UiSpinner v-if="acting.busy.value" :size="12" /><component :is="JOB_ICONS[jobAction]" v-else :size="13" aria-hidden="true" />{{ t(`forge.pipeline.${jobAction}`) }}</button>
          <IconButton v-if="job.url" :icon="ExternalLink" :size="14" :label="t('forge.openInBrowser')" @click="openWeb(job.url)" />
          <ActionError v-if="acting.error.value" class="w-full" :error="acting.error.value" />
        </div>
        <p v-if="!jobId" class="p-4 text-muted">{{ t("forge.pipeline.pick") }}</p>
        <UiError v-else-if="logError && !logData" :error="logError" :on-retry="() => log.load()" />
        <p v-else-if="!logData" role="status" class="flex items-center gap-2 p-4 text-muted"><UiSpinner v-if="logBusy" />{{ t("common.loading") }}</p>
        <template v-else>
          <p v-if="logData.truncated" class="border-b border-line px-4 py-1.5 text-xs text-muted">{{ t("forge.pipeline.truncated") }}</p>
          <pre ref="box" tabindex="0" class="selectable min-h-0 flex-1 overflow-auto whitespace-pre-wrap px-4 py-2 font-mono text-xs [overflow-wrap:anywhere]" :aria-label="t('forge.pipeline.log', { name: job?.name ?? '' })">{{ logData.text || t("forge.pipeline.noLog") }}</pre>
        </template>
      </div>
    </div>
  </div>
</template>
