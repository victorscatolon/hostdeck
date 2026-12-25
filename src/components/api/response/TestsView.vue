<script setup lang="ts">
import { CircleCheck, CircleMinus, CircleX } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import type { ApiTest } from "@/ipc/bindings/ApiTest";
import type { ApiTestStatus } from "@/ipc/bindings/ApiTestStatus";
import SegmentedTabs from "../fields/SegmentedTabs.vue";
const props = defineProps<{ tests: ApiTest[]; blocked: boolean }>();
const emit = defineEmits<{ write: [] }>();
const { t } = useI18n();
const filter = ref<"all" | ApiTestStatus>("all");
const tabs = computed(() => (["all", "failed", "passed", "skipped"] as const).map((id) => ({ id, label: t(`api.pane.tests.${id}`), mark: id === "all" ? props.tests.length : props.tests.filter((x) => x.status === id).length })).filter((x) => x.id === "all" || x.mark));
const rows = computed(() => props.tests.filter((x) => filter.value === "all" || x.status === filter.value));
const ICON = { passed: CircleCheck, failed: CircleX, skipped: CircleMinus };
</script>
<template>
  <UiEmpty v-if="!tests.length" small :title="t(blocked ? 'api.pane.tests.blocked' : 'api.pane.tests.none')" :body="t(blocked ? 'api.pane.tests.blockedBody' : 'api.pane.tests.noneBody')"><button v-if="!blocked" type="button" class="btn" @click="emit('write')">{{ t("api.pane.tests.write") }}</button></UiEmpty>
  <div v-else>
    <SegmentedTabs v-if="tabs.length > 2" v-model="filter" class="px-2 py-1" :items="tabs" :label="t('api.pane.tests.filter')" />
    <ul>
      <li v-for="(x, i) in rows" :key="i" class="flex items-start gap-2 border-b border-line px-3 py-1.5">
        <component :is="ICON[x.status]" :size="14" class="mt-0.5 shrink-0" :class="x.status === 'failed' ? 'text-danger' : x.status === 'passed' ? 'text-accent' : 'text-muted'" :aria-label="t(`api.pane.tests.${x.status}`)" />
        <div class="selectable min-w-0"><p :class="x.status === 'skipped' && 'text-muted'">{{ x.name }}</p><p v-if="x.message" class="mt-0.5 whitespace-pre-wrap font-mono text-xs text-muted [overflow-wrap:anywhere]">{{ x.message }}</p></div>
      </li>
    </ul>
  </div>
</template>
