<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import EnvBadge from "@/components/EnvBadge.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiSearch from "@/components/ui/UiSearch.vue";
import UiSwitch from "@/components/ui/UiSwitch.vue";
import UiWarning from "@/components/ui/UiWarning.vue";
import type { McpAccess } from "@/ipc/bindings/McpAccess";
import type { McpArea } from "@/ipc/bindings/McpArea";
import type { McpConfig } from "@/ipc/bindings/McpConfig";
import { AREA_ICONS, AREAS, itemsOf, withAccess, type AreaItem } from "@/lib/agents/areas";
import { useMcp } from "@/stores/mcp";
import { useUi } from "@/stores/ui";
import AccessChoice from "./AccessChoice.vue";

const props = defineProps<{ config: McpConfig }>();
const { t } = useI18n();
const mcp = useMcp();
const ui = useUi();
const area = ref<McpArea>("hosts");
const search = ref("");
watch(area, () => (search.value = ""));

const accessOf = (a: McpArea, id: string) => props.config.grants[a]?.[id] ?? null;
/** Items deleted meanwhile may still be in the configuration: they do not count. */
const all = computed(() => new Map(AREAS.map((a) => [a, itemsOf(a)])));
const granted = computed(() => new Map(AREAS.map((a) => [a, (all.value.get(a) ?? []).filter((i) => accessOf(a, i.id)).length])));
const nothing = computed(() => !props.config.newDashboards && [...granted.value.values()].every((n) => !n));
const tabs = computed(() => AREAS.map((id) => ({ id, label: t(`agents.area.${id}`), mark: granted.value.get(id) || null })));
const items = computed(() => all.value.get(area.value) ?? []);
const shown = computed(() => {
  const words = search.value.trim().toLowerCase();
  return words ? items.value.filter((i) => `${i.name} ${i.detail}`.toLowerCase().includes(words)) : items.value;
});
const common = computed(() => {
  const first = shown.value.length ? accessOf(area.value, shown.value[0].id) : null;
  return shown.value.every((i) => accessOf(area.value, i.id) === first) ? first : undefined;
});

async function set(targets: AreaItem[], access: McpAccess | null) {
  const own = area.value;
  // What the connection does not allow stays at reading.
  const writes = access === "write" ? targets.filter((i) => !i.readOnly) : [];
  const production = writes.filter((i) => i.env === "production" && accessOf(own, i.id) !== "write");
  if (production.length && !(await ui.confirm({ title: t("agents.productionTitle"), body: t("agents.productionBody"), items: production.map((i) => i.name), confirmLabel: t("agents.allowWrite"), danger: true }))) return;
  // The configuration may have changed during the question.
  let next = mcp.config ?? props.config;
  next = withAccess(next, own, targets.map((i) => i.id), access === "write" ? "read" : access);
  if (writes.length) next = withAccess(next, own, writes.map((i) => i.id), "write");
  mcp.save(next).catch(ui.fail);
}
const setNew = (value: boolean) => mcp.save({ ...(mcp.config ?? props.config), newDashboards: value }).catch(ui.fail);
</script>
<template>
  <div>
    <UiWarning class="mb-4 max-w-[760px]" :title="t('agents.leaves')" :body="t('agents.leavesBody')" />
    <p v-if="nothing" class="mb-3 max-w-[760px]"><strong class="font-semibold">{{ t("agents.nothingAllowed") }}.</strong> <span class="text-muted">{{ t("agents.nothingAllowedBody") }}</span></p>
    <SegmentedTabs v-model="area" class="mb-2 flex-wrap" :items="tabs" :label="t('agents.view.access')" />
    <p class="mb-3 max-w-[76ch] text-pretty text-muted">{{ t(`agents.areaBody.${area}`) }}</p>
    <UiSwitch v-if="area === 'dashboards'" class="mb-4 max-w-[760px]" :model-value="config.newDashboards" :label="t('agents.newDashboards')" :hint="t('agents.newDashboardsHint')" @update:model-value="setNew" />
    <UiEmpty v-if="!items.length" small :icon="AREA_ICONS[area]" :title="t(`agents.emptyArea.${area}`)" />
    <template v-else>
      <div class="flex flex-wrap items-center gap-3 border-b border-line py-2">
        <UiSearch v-model="search" :label="t('agents.search', { area: t(`agents.area.${area}`).toLowerCase() })" />
        <div v-if="shown.length > 1" class="ml-auto flex items-center gap-2"><span class="text-xs text-muted">{{ t("agents.all") }}</span><AccessChoice :model-value="common" :area="area" :label="t('agents.access.of', { name: t('agents.all') })" @update:model-value="set(shown, $event)" /></div>
      </div>
      <p v-if="!shown.length" class="py-5 text-center text-muted" role="status">{{ t("agents.noMatch") }}</p>
      <ul v-else>
        <li v-for="i in shown" :key="i.id" class="flex min-h-9 items-center gap-2.5 border-b border-line py-1">
          <component :is="AREA_ICONS[area]" :size="15" class="shrink-0 text-faint" aria-hidden="true" />
          <div class="min-w-0 flex-1">
            <p class="flex min-w-0 items-center gap-2"><span class="min-w-0 truncate font-medium">{{ i.name }}</span><EnvBadge :env="i.env" /></p>
            <p v-if="i.detail || i.readOnly" class="truncate text-xs text-faint"><span class="font-mono">{{ i.detail }}</span><template v-if="i.readOnly">{{ i.detail ? " · " : "" }}{{ t("agents.readOnlyConnection") }}</template></p>
          </div>
          <AccessChoice :model-value="accessOf(area, i.id)" :area="area" :read-only="i.readOnly" :label="t('agents.access.of', { name: i.name })" @update:model-value="set([i], $event)" />
        </li>
      </ul>
    </template>
  </div>
</template>
