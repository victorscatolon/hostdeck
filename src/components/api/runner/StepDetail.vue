<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import BodyView from "@/components/api/response/BodyView.vue";
import ConsoleView from "@/components/api/response/ConsoleView.vue";
import NameValues from "@/components/api/response/NameValues.vue";
import StatusLine from "@/components/api/response/StatusLine.vue";
import TestsView from "@/components/api/response/TestsView.vue";
import ApiError from "@/components/api/fields/ApiError.vue";
import type { ApiRunStep } from "@/ipc/bindings/ApiRunStep";
/** One response of the run: what was sent, what came back and what the tests said. */
const props = defineProps<{ step: ApiRunStep }>();
defineEmits<{ open: [] }>();
const { t } = useI18n();
type View = "failure" | "tests" | "response" | "sent" | "console";
const result = computed(() => props.step.result);
const tabs = computed(() => {
  const { failure, tests, response, logs, scriptErrors } = result.value;
  const list: { id: View; label: string; mark?: number | string | null }[] = [];
  const add = (id: View, mark?: number | string | null) => list.push({ id, label: t(`api.shell.runner.${id}`), mark });
  if (failure) add("failure");
  if (tests.length) add("tests", `${tests.filter((x) => x.status === "passed").length}/${tests.length}`);
  if (response) add("response");
  add("sent");
  if (logs.length || scriptErrors.length) add("console", logs.length + scriptErrors.length);
  return list;
});
const view = ref<View>("sent");
// The reason of an error comes first; otherwise the same view stays while going through the results.
watch(() => props.step, () => {
  if (result.value.failure) view.value = "failure";
  else if (result.value.scriptErrors.length) view.value = "console";
  else if (!tabs.value.some((x) => x.id === view.value) || view.value === "sent") view.value = tabs.value[0].id;
}, { immediate: true });
</script>
<template>
  <section class="flex h-full min-h-0 flex-col" :aria-label="step.name">
    <header class="flex h-9 shrink-0 items-center gap-3 border-b border-line pl-3 pr-1.5">
      <h3 class="min-w-0 truncate font-semibold">{{ step.name }}</h3>
      <StatusLine v-if="result.response" :response="result.response" />
      <span class="flex-1" />
      <button type="button" class="btn btn-quiet h-6! shrink-0 px-2! text-xs" @click="$emit('open')">{{ t("api.shell.runner.openRequest") }}</button>
    </header>
    <SegmentedTabs v-model="view" class="shrink-0 border-b border-line px-2 py-1" :items="tabs" :label="step.name" />
    <div class="min-h-0 flex-1 overflow-y-auto">
      <div v-if="view === 'failure' && result.failure" class="p-3">
        <ApiError v-if="result.failure.error" :error="result.failure.error" />
        <p v-else class="text-muted">{{ t("api.shell.runner.state.error") }}</p>
      </div>
      <TestsView v-else-if="view === 'tests'" :tests="result.tests" :blocked="result.scriptsBlocked" />
      <BodyView v-else-if="view === 'response' && result.response" :key="result.response.id" :response="result.response" :title="step.name" :visualizer="false" />
      <div v-else-if="view === 'sent'">
        <p class="selectable px-3 py-2 font-mono text-xs [overflow-wrap:anywhere]"><span class="font-semibold">{{ result.sent.method }}</span> {{ result.sent.url }}</p>
        <NameValues :rows="result.sent.headers" :label="t('api.shell.runner.sent')" />
        <pre v-if="result.sent.body" class="selectable whitespace-pre-wrap border-t border-line px-3 py-2 font-mono text-xs [overflow-wrap:anywhere]">{{ result.sent.body }}</pre>
      </div>
      <ConsoleView v-else :result="result" :name="step.name" @go-to="$emit('open')" />
    </div>
  </section>
</template>
