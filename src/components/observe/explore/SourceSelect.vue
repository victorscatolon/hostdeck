<script setup lang="ts">
import { ChartLine, Database } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import StateDot from "@/components/StateDot.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import { parseSourceRef } from "@/lib/observe/parse";
import { sameSource, sourceName } from "@/lib/observe/sources";
import { useConnections } from "@/stores/connections";

const props = defineProps<{ sources: SourceRef[] }>();
const model = defineModel<SourceRef | null>({ required: true });
const { t } = useI18n();
const connections = useConnections();
/** The one in use stays in the list even when it is not one of those offered. */
const list = computed(() => (model.value && sourceName(model.value) && !props.sources.some((s) => sameSource(s, model.value)) ? [...props.sources, model.value] : props.sources));
const id = (s: SourceRef) => JSON.stringify(s);
const options = computed(() => list.value.map((s) => ({ value: id(s), label: s.type === "host" ? t("observe.explore.hostOption", { name: sourceName(s) }) : (sourceName(s) ?? "") })));
const at = (value: string) => list.value.find((s) => id(s) === value);
const value = computed({ get: () => (model.value ? (options.value.find((o) => sameSource(at(o.value)!, model.value))?.value ?? "") : ""), set: (v) => (model.value = v ? parseSourceRef(JSON.parse(v)) : null) });
const hostOf = (v: string) => {
  const s = at(v);
  return s?.type === "host" ? s.hostId : null;
};
</script>
<template>
  <UiSelect v-model="value" :options="options" :label="t('observe.explore.source')" :placeholder="t('observe.explore.chooseSource')">
    <template #icon="{ value: v }">
      <span class="grid w-3.5 shrink-0 place-items-center">
        <StateDot v-if="hostOf(v)" :state="connections.stateOf(hostOf(v)!)" />
        <component :is="at(v)?.type === 'database' ? Database : ChartLine" v-else :size="13" class="text-muted" aria-hidden="true" />
      </span>
    </template>
  </UiSelect>
</template>
