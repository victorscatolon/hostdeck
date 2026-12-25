<script setup lang="ts">
import { Copy, EllipsisVertical, FileInput, FileOutput, LayoutDashboard, Pencil, Plus, Settings2, Star, TextCursorInput, Trash2 } from "@lucide/vue";
import { computed, onBeforeUnmount, reactive, useTemplateRef } from "vue";
import { useI18n } from "vue-i18n";
import EnvBadge from "@/components/EnvBadge.vue";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import ViewPage from "@/components/ViewPage.vue";
import ViewSection from "@/components/ViewSection.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { Dashboard } from "@/ipc/bindings/Dashboard";
import type { ObserveSource } from "@/ipc/bindings/ObserveSource";
import { observeTest, opCancel } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { newId } from "@/lib/layout";
import { deleteDashboard, deleteSource, duplicateDashboard, exportDashboard, kindName, openDashboard, renameDashboard, usesSource } from "@/lib/observe/dashboards";
import { periodLabel } from "@/lib/observe/period-options";
import { SOURCE_FORMS } from "@/lib/observe/source-kinds";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

const props = defineProps<{ leafId: string }>();
const { t } = useI18n();
const entities = useEntities();
const ui = useUi();
const attempt = (work: Promise<unknown>) => void work.catch(ui.fail);

const dashboards = computed(() => [...entities.lists.dashboard].sort((a, b) => Number(b.favorite) - Number(a.favorite)));
const count = computed(() => {
  const n = new Map<string, number>();
  for (const w of entities.lists.widget) n.set(w.dashboardId, (n.get(w.dashboardId) ?? 0) + 1);
  return n;
});
const about = (d: Dashboard) => {
  const n = count.value.get(d.id) ?? 0;
  return `${t("observe.dashboard.widgets", { n }, n)} · ${periodLabel(d.rangeMinutes || 60)}`;
};
const favorite = (d: Dashboard) => attempt(entities.save("dashboard", { ...d, favorite: !d.favorite }));
const menuOf = (d: Dashboard): MenuItem[] => [
  { label: t("observe.dashboard.rename"), icon: TextCursorInput, run: () => attempt(renameDashboard(d)) },
  { label: t("observe.dashboard.settings"), icon: Settings2, run: () => ui.open("dashboardEdit", { value: d }) },
  { label: t("common.duplicate"), icon: Copy, run: () => attempt(duplicateDashboard(d)) },
  { label: t("observe.dashboard.export"), icon: FileOutput, run: () => attempt(exportDashboard(d)) },
  { separator: true },
  { label: t("common.delete"), icon: Trash2, danger: true, run: () => attempt(deleteDashboard(d)) },
];

// Sources
const usedBy = (s: ObserveSource) => entities.lists.widget.filter((w) => usesSource(w, s.id) && entities.dashboardById.has(w.dashboardId)).length;
const place = (s: ObserveSource) => {
  const { accountId, projectId, subscriptionId, profile, region } = s.options;
  const where = s.url || [accountId || projectId || subscriptionId, profile, region].filter(Boolean).join(" · ");
  const via = s.hostId ? t("observe.source.via", { name: entities.hostById.get(s.hostId)?.name ?? t("host.missing") }) : "";
  return [where, via].filter(Boolean).join(" ");
};
interface Test {
  opId: string | null;
  ok?: string;
  error?: AppError;
}
const tests = reactive(new Map<string, Test>());
async function test(s: ObserveSource) {
  const opId = newId();
  tests.set(s.id, { opId });
  try {
    const { description } = await observeTest(s, null, opId);
    if (tests.get(s.id)?.opId === opId) tests.set(s.id, { opId: null, ok: description });
  } catch (e) {
    if (tests.get(s.id)?.opId === opId) tests.set(s.id, { opId: null, error: toAppError(e) });
  }
}
const first = useTemplateRef<HTMLButtonElement>("first");
const unregister = useTabs().register(props.leafId, { focus: () => first.value?.focus() });
onBeforeUnmount(() => {
  unregister();
  for (const { opId } of tests.values()) if (opId) void opCancel(opId).catch(() => undefined);
});
</script>
<template>
  <ViewPage :title="t('nav.dashboards')" :body="t('observe.dashboard.pageBody')" :empty="entities.loaded && !dashboards.length && !entities.lists.observeSource.length">
    <template #empty>
      <UiEmpty fill :icon="LayoutDashboard" :title="t('observe.dashboard.none')" :body="t('observe.dashboard.noneBody')">
        <button ref="first" type="button" class="btn btn-primary" @click="ui.open('dashboardNew', {})"><Plus :size="14" aria-hidden="true" />{{ t("observe.dashboard.new") }}</button>
        <button type="button" class="btn" @click="ui.open('observeSource', {})"><Plus :size="14" aria-hidden="true" />{{ t("observe.source.new") }}</button>
        <button type="button" class="btn" @click="ui.open('import', { areas: ['dashboards'] })"><FileInput :size="14" aria-hidden="true" />{{ t("import.action") }}</button>
      </UiEmpty>
    </template>
    <template #actions>
      <button type="button" class="btn" @click="ui.open('import', { areas: ['dashboards'] })"><FileInput :size="14" aria-hidden="true" />{{ t("import.action") }}</button>
      <button ref="first" type="button" class="btn btn-primary" @click="ui.open('dashboardNew', {})"><Plus :size="14" aria-hidden="true" />{{ t("observe.dashboard.new") }}</button>
    </template>
    <ViewSection :title="t('observe.dashboard.list')">
      <UiEmpty v-if="entities.loaded && !dashboards.length" small class="max-w-none! rounded-md border border-dashed border-line" :title="t('observe.dashboard.none')" :body="t('observe.dashboard.noneBody')" />
      <ul v-else class="border-t border-line">
        <li v-for="d in dashboards" :key="d.id" class="flex items-center gap-1 border-b border-line py-1.5">
          <IconButton :icon="Star" :size="14" :class="d.favorite && 'text-accent! [&_svg]:fill-current'" :aria-pressed="d.favorite" class="bg-transparent!" :label="t(d.favorite ? 'observe.dashboard.unfavorite' : 'observe.dashboard.favorite', { name: d.name })" @click="favorite(d)" />
          <button type="button" class="group flex min-w-0 flex-1 flex-wrap items-baseline gap-x-3 rounded-sm px-1.5 py-1 text-left" @click="openDashboard(d.id)"><span class="min-w-0 truncate font-semibold group-hover:underline">{{ d.name }}</span><span class="text-xs text-muted">{{ about(d) }}</span></button>
          <UiMenu :items="menuOf(d)" align="end"><IconButton :icon="EllipsisVertical" :size="14" :label="t('observe.dashboard.menuOf', { name: d.name })" /></UiMenu>
        </li>
      </ul>
    </ViewSection>
    <ViewSection :title="t('observe.source.list')" :body="t('observe.source.body')">
      <template #actions><button type="button" class="btn" @click="ui.open('observeSource', {})"><Plus :size="14" aria-hidden="true" />{{ t("observe.source.new") }}</button></template>
      <UiEmpty v-if="entities.loaded && !entities.lists.observeSource.length" small class="max-w-none! rounded-md border border-dashed border-line" :title="t('observe.source.none')" :body="t('observe.source.noneBody')" />
      <ul v-else class="border-t border-line">
        <li v-for="s in entities.lists.observeSource" :key="s.id" class="border-b border-line py-2">
          <div class="flex items-center gap-3">
            <component :is="SOURCE_FORMS[s.kind].icon" :size="18" :stroke-width="1.5" class="shrink-0 text-muted" aria-hidden="true" />
            <div class="min-w-0 flex-1">
              <p class="flex items-center gap-2"><span class="truncate font-semibold">{{ s.name }}</span><EnvBadge :env="s.environment" /><span class="shrink-0 text-xs text-muted">{{ kindName(s.kind) }}</span></p>
              <p class="truncate font-mono text-xs text-muted">{{ place(s) }}</p>
            </div>
            <span class="hidden w-28 shrink-0 text-right text-xs text-muted @2xl:block">{{ t("observe.source.usedBy", { n: usedBy(s) }, usedBy(s)) }}</span>
            <div class="flex shrink-0 items-center gap-0.5">
              <button type="button" class="btn mr-1" :disabled="!!tests.get(s.id)?.opId" :aria-label="t('observe.source.testOf', { name: s.name })" @click="test(s)"><UiSpinner v-if="tests.get(s.id)?.opId" :size="12" />{{ t("observe.source.testShort") }}</button>
              <IconButton :icon="Pencil" :size="14" :label="t('observe.source.edit', { name: s.name })" @click="ui.open('observeSource', { value: s })" />
              <IconButton :icon="Trash2" :size="14" :label="t('observe.source.deleteOf', { name: s.name })" @click="attempt(deleteSource(s))" />
            </div>
          </div>
          <p v-if="tests.get(s.id)?.ok !== undefined" role="status" class="mt-1 pl-[30px] text-xs text-accent">{{ t("observe.source.testOk") }} <span class="text-muted">{{ tests.get(s.id)!.ok }}</span></p>
          <p v-else-if="tests.get(s.id)?.error" role="alert" class="selectable mt-1 pl-[30px] text-xs [overflow-wrap:anywhere]"><span class="font-medium text-danger">{{ t(`errors.${tests.get(s.id)!.error!.code}.title`) }}</span> <span class="text-muted">{{ t(`errors.${tests.get(s.id)!.error!.code}.action`) }} {{ tests.get(s.id)!.error!.message }}</span></p>
        </li>
      </ul>
    </ViewSection>
  </ViewPage>
</template>
