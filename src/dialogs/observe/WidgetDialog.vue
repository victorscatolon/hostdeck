<script setup lang="ts">
import { Play } from "@lucide/vue";
import { computed, onBeforeUnmount, reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import RefPicker from "@/components/observe/RefPicker.vue";
import WidgetView from "@/components/observe/WidgetView.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { CatalogItem } from "@/ipc/bindings/CatalogItem";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { Widget } from "@/ipc/bindings/Widget";
import type { WidgetKind } from "@/ipc/bindings/WidgetKind";
import { catalogOf, newDashboard, openDashboard, presetName, widgetsOf } from "@/lib/observe/dashboards";
import { toDraft, toQuery } from "@/lib/observe/explore";
import { capabilitiesFor, loadCapabilities, reachable, useOperation } from "@/lib/observe/explore-query";
import { newQuery } from "@/lib/observe/parse";
import { prepareWidget, requestOf, SERVICE_PRESETS } from "@/lib/observe/prepare";
import { useWidgetQuery } from "@/lib/observe/refresh";
import { sourceHost, sourceName } from "@/lib/observe/sources";
import { arrange, DEFAULT_SIZE, freePlace, kindsFor, SIGNAL_OF } from "@/lib/observe/widgets";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import { useUi, type DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["observeWidget"]>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const entities = useEntities();
const ui = useUi();
const { busy: savingNow, error: saveError, submit } = useSubmit();
const NEW = "\u0001new";

const form = reactive({
  title: props.value.title,
  kind: props.value.kind,
  source: props.value.source,
  hostId: props.value.hostId,
  dashboardId: props.value.dashboardId || (entities.lists.dashboard[0]?.id ?? NEW),
  draft: toDraft(props.value.query),
});
/** An imported query only stops asking for a review once the user has run it or written another. */
const reviewed = ref(!props.value.needsReview);
const byHand = ref(form.draft.advanced);
const touched = ref(false);
const dashboards = computed(() => [...entities.lists.dashboard.map((d) => ({ value: d.id, label: d.name })), { value: NEW, label: t("observe.dashboard.new") }]);
const dashboard = computed(() => entities.dashboardById.get(form.dashboardId));

const capsReady = ref(false);
void loadCapabilities().then(() => (capsReady.value = true), ui.fail);
const caps = computed(() => (capsReady.value ? capabilitiesFor(form.source) : null));
const kinds = computed(() => (caps.value ? kindsFor(caps.value.signals) : []));
const sourceKind = computed(() => (form.source?.type === "source" ? entities.sourceById.get(form.source.sourceId)?.kind : undefined));
const grafana = computed(() => sourceKind.value === "grafana");
/** The address already says everything. */
const nothingToChoose = computed(() => sourceKind.value === "httpJson");
const signal = computed(() => form.draft.signal);
/** The query language of what the widget shows; null if there is only the list. */
const language = computed(() => caps.value?.languages[signal.value] ?? null);
function setKind(kind: WidgetKind) {
  form.kind = kind;
  if (form.draft.signal === SIGNAL_OF[kind]) return;
  form.draft = { ...form.draft, signal: SIGNAL_OF[kind], preset: "", expression: "", advanced: false };
  byHand.value = false;
}
function setSource(source: SourceRef | null) {
  form.source = source;
  form.draft = { ...toDraft(newQuery(signal.value)), filters: form.draft.filters };
  byHand.value = false;
  reviewed.value = true;
}
watch(kinds, (now) => {
  if (now.length && !now.includes(form.kind)) setKind(now[0]);
});

// What the source has to choose from
const presets = useOperation<CatalogItem[]>();
const metrics = useOperation<CatalogItem[]>();
const dataSources = useOperation<CatalogItem[]>();
const services = useOperation<CatalogItem[]>();
const search = ref("");
/** Listing goes through the SSH host: with it disconnected, only when asked. */
const asked = ref(false);
const canList = computed(() => !!form.source && (asked.value || form.source.type === "database" || reachable(form.source)));
watch([() => form.source, canList, capsReady], ([source, can]) => {
  for (const x of [presets, metrics, dataSources, services]) x.reset();
  if (!source || !can || !capsReady.value) return;
  void presets.run((id) => catalogOf(source, "presets", id));
  if (grafana.value) void dataSources.run((id) => catalogOf(source, "dataSources", id));
  if (source.type !== "database" && !nothingToChoose.value) void services.run((id) => catalogOf(source, "services", id));
}, { immediate: true });
let typing: ReturnType<typeof setTimeout> | undefined;
watch([() => form.source, canList, () => form.draft.dataSource, search, signal], ([source, can, dataSource, text], before) => {
  clearTimeout(typing);
  if (!source || !can || signal.value !== "metrics" || !language.value || source.type === "database" || (grafana.value && !dataSource)) return metrics.reset();
  typing = setTimeout(() => void metrics.run((id) => catalogOf(source, "metrics", id, text.trim(), dataSource)), before?.[3] === text ? 0 : 300);
}, { immediate: true });
const matches = (i: CatalogItem) => `${presetName(i.id, i.name)} ${i.detail}`.toLowerCase().includes(search.value.trim().toLowerCase());
const MAX_LIST = 200;
const choices = computed(() => [
  ...(presets.data.value ?? []).filter((i) => (i.signal ?? "metrics") === signal.value && matches(i)).map((i) => ({ key: `p:${i.id}`, name: presetName(i.id, i.name), detail: i.detail, chosen: !form.draft.advanced && form.draft.preset === i.id, pick: () => ((form.draft.advanced = false), (form.draft.preset = i.id)) })),
  ...(metrics.data.value ?? []).slice(0, MAX_LIST).map((i) => ({ key: `m:${i.id}`, name: i.name || i.id, detail: i.detail, chosen: form.draft.advanced && form.draft.expression === i.id, pick: () => ((form.draft.advanced = true), (form.draft.expression = i.id), (form.draft.preset = "")) })),
]);
const hasList = computed(() => signal.value === "metrics" && !nothingToChoose.value);
const listing = computed(() => presets.busy.value || metrics.busy.value);
const listError = computed(() => presets.error.value ?? metrics.error.value ?? dataSources.error.value);
const dataSourceOptions = computed(() => (dataSources.data.value ?? []).map((i) => ({ value: i.id, label: [i.name || i.id, i.detail].filter(Boolean).join(" · ") })));
function setByHand(on: boolean) {
  byHand.value = on;
  form.draft.advanced = on || (metrics.data.value ?? []).some((i) => i.id === form.draft.expression);
}
const CONTAINER_PRESETS = new Set(["containers", "containerCpu", "containerMemory"]);
const serviceNeeded = computed(() => !form.draft.advanced && SERVICE_PRESETS.has(form.draft.preset));
/** Only the queries that look at the filters show them. */
const filterable = computed(() => !byHand.value && !!form.source && form.source.type !== "database" && (signal.value !== "metrics" || serviceNeeded.value || (form.source.type === "host" && CONTAINER_PRESETS.has(form.draft.preset))));

// Preview
const minutes = computed(() => props.minutes ?? dashboard.value?.rangeMinutes ?? 60);
const query = computed(() => toQuery(form.draft));
const prepared = computed(() => (capsReady.value ? prepareWidget({ source: form.source, query: query.value, needsReview: !reviewed.value }, dashboard.value?.variables ?? []) : null));
const preview = useWidgetQuery();
const key = computed(() => (prepared.value?.ok ? JSON.stringify([prepared.value.source, prepared.value.query]) : ""));
const shownKey = ref("");
/** Text being written, and a host that is not connected, wait for the button. */
const automatic = computed(() => !byHand.value && canList.value);
function show() {
  if (!prepared.value?.ok && !reviewed.value) reviewed.value = true;
  if (!prepared.value?.ok) return;
  asked.value = true;
  shownKey.value = key.value;
  void preview.run(requestOf(prepared.value, minutes.value), "replace");
}
let waiting: ReturnType<typeof setTimeout> | undefined;
watch([key, automatic], ([now, auto]) => {
  clearTimeout(waiting);
  if (now === shownKey.value) return;
  if (!now) preview.reset();
  if (now && auto) waiting = setTimeout(show, 400);
});
// What is already saved shows at once, written by hand or not.
watch(capsReady, () => {
  if (props.value.id && key.value && canList.value) show();
});
onBeforeUnmount(() => {
  clearTimeout(waiting);
  clearTimeout(typing);
});
const outdated = computed(() => !!preview.loaded.value && key.value !== shownKey.value);
const blocked = computed(() => {
  const p = prepared.value;
  if (!p || p.ok) return null;
  if (p.reason === "variable") return t(`observe.dashboard.variable.${p.problem.reason}`, { name: `$${p.problem.name}` });
  return p.reason === "noSource" ? t("observe.dashboard.chooseSource") : t(`observe.dashboard.problem.${p.reason}`);
});

// Saving
const suggested = computed(() => {
  if (form.draft.advanced && !byHand.value) return choices.value.find((c) => c.chosen)?.name ?? form.draft.expression;
  const { preset } = form.draft;
  if (!form.draft.advanced && signal.value === "metrics" && preset) return presetName(preset, presets.data.value?.find((i) => i.id === preset)?.name);
  return nothingToChoose.value || signal.value !== "metrics" ? [t(`observe.dashboard.kind.${form.kind}`), sourceName(form.source)].filter(Boolean).join(" · ") : "";
});
const title = computed(() => form.title.trim() || suggested.value);
const complete = computed(() => !!form.source && !!title.value && (!prepared.value || prepared.value.ok || prepared.value.reason === "review" || prepared.value.reason === "variable"));
const linked = computed({ get: (): SourceRef | null => (form.hostId ? { type: "host", hostId: form.hostId } : null), set: (ref) => (form.hostId = ref?.type === "host" ? ref.hostId : null) });
const ownHost = computed(() => entities.hostById.get(sourceHost(form.source) ?? "")?.name);
const save = () => {
  touched.value = true;
  if (!complete.value) return;
  void submit(async () => {
    const created = form.dashboardId === NEW ? await entities.save("dashboard", { ...newDashboard(), name: title.value }) : null;
    const dashboardId = created?.id ?? form.dashboardId;
    const place = props.value.id ? props.value.place : freePlace(arrange(widgetsOf(dashboardId)), DEFAULT_SIZE[form.kind]);
    const saved: Widget = { ...props.value, dashboardId, title: title.value, kind: form.kind, source: form.source, sourceHint: "", hostId: form.hostId, query: query.value, needsReview: !reviewed.value && !!query.value.expression, place };
    await entities.save("widget", saved);
    emit("close");
    if (!props.value.dashboardId) openDashboard(dashboardId);
  });
};
</script>
<template>
  <UiDialog :title="t(value.id ? 'observe.dashboard.editWidget' : 'observe.dashboard.newWidget')" :width="920" @close="emit('close')">
    <form id="widget-form" class="@container" novalidate @submit.prevent="save">
      <div class="grid gap-x-6 gap-y-4 @2xl:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
        <div class="flex min-w-0 flex-col gap-3">
          <UiField v-if="!value.dashboardId" v-slot="{ id }" :label="t('observe.dashboard.one')"><UiSelect :id="id" v-model="form.dashboardId" :options="dashboards" /></UiField>
          <UiField v-slot="{ id }" :label="t('observe.dashboard.source')" :error="touched && !form.source ? t('form.required') : null" :hint="!form.source && value.sourceHint ? t('observe.dashboard.hint', { name: value.sourceHint }) : undefined"><RefPicker :id="id" :model-value="form.source" :placeholder="t('observe.dashboard.sourcePlaceholder')" @update:model-value="setSource" /></UiField>
          <fieldset v-if="kinds.length">
            <legend class="mb-1 text-xs font-medium text-muted">{{ t("observe.dashboard.showAs") }}</legend>
            <div class="flex flex-wrap gap-1.5">
              <label v-for="k in kinds" :key="k" class="flex h-7 items-center rounded-md border px-2.5 has-focus-visible:outline-2 has-focus-visible:outline-offset-1 has-focus-visible:outline-accent" :class="form.kind === k ? 'border-accent bg-accent-soft font-medium' : 'border-edge bg-raised hover:bg-hover'"><input type="radio" name="kind" class="sr-only" :value="k" :checked="form.kind === k" @change="setKind(k)" />{{ t(`observe.dashboard.kind.${k}`) }}</label>
            </div>
          </fieldset>
          <UiField v-if="grafana && signal !== 'alerts'" v-slot="{ id }" :label="t('observe.dashboard.dataSource')" :error="touched && !form.draft.dataSource ? t('form.required') : null"><UiSelect v-if="dataSources.data.value" :id="id" v-model="form.draft.dataSource" :options="dataSourceOptions" :placeholder="t('observe.source.choose')" /><input v-else :id="id" v-model="form.draft.dataSource" type="text" class="field font-mono" spellcheck="false" :placeholder="dataSources.busy.value ? t('observe.dashboard.loading') : 'uid'" /></UiField>
          <p v-if="form.source && !canList" class="flex flex-wrap items-center gap-2 text-xs text-muted">{{ t("observe.dashboard.notConnected") }}<button type="button" class="btn" @click="asked = true">{{ t("observe.dashboard.connect") }}</button></p>
          <template v-if="form.source && !nothingToChoose">
            <div v-if="language && hasList" class="flex gap-4" role="radiogroup" :aria-label="t('observe.dashboard.query')">
              <label class="flex items-center gap-1.5"><input type="radio" name="mode" class="accent-(--accent)" :checked="!byHand" @change="setByHand(false)" />{{ t("observe.dashboard.fromList") }}</label>
              <label class="flex items-center gap-1.5"><input type="radio" name="mode" class="accent-(--accent)" :checked="byHand" @change="setByHand(true)" />{{ t("observe.dashboard.byHand", { language }) }}</label>
            </div>
            <UiCheck v-else-if="language" :model-value="byHand" :label="t('observe.dashboard.byHand', { language })" @update:model-value="setByHand($event === true)" />
            <UiField v-if="byHand" v-slot="{ id, describedby }" :label="t('observe.dashboard.query')" :hint="t('observe.dashboard.queryHint')"><textarea :id="id" v-model="form.draft.expression" rows="6" class="field font-mono text-xs" spellcheck="false" autocomplete="off" :aria-describedby="describedby" @input="reviewed = true" @keydown.ctrl.enter.prevent="show" @keydown.meta.enter.prevent="show" /></UiField>
            <div v-else-if="hasList && canList">
              <input v-model="search" type="text" class="field" :placeholder="t('observe.dashboard.searchMetric')" :aria-label="t('observe.dashboard.searchMetric')" @keydown.enter.prevent />
              <div role="radiogroup" :aria-label="t('observe.dashboard.metric')" class="mt-1.5 max-h-52 min-h-16 overflow-y-auto rounded-md border border-line">
                <label v-for="c in choices" :key="c.key" class="flex items-baseline gap-2 border-b border-line px-2.5 py-1 last:border-0" :class="c.chosen ? 'bg-accent-soft' : 'hover:bg-hover'">
                  <input type="radio" name="metric" class="translate-y-0.5 accent-(--accent)" :checked="c.chosen" @change="c.pick()" />
                  <span class="min-w-0 flex-1"><span class="block [overflow-wrap:anywhere]">{{ c.name }}</span><span v-if="c.detail" class="block truncate text-xs text-muted" :title="c.detail">{{ c.detail }}</span></span>
                </label>
                <p v-if="!choices.length" class="flex items-center gap-2 px-2.5 py-3 text-muted"><UiSpinner v-if="listing" :size="13" />{{ t(listing ? "observe.dashboard.loading" : grafana && !form.draft.dataSource ? "observe.dashboard.problem.noDataSource" : "observe.dashboard.noMetric") }}</p>
              </div>
            </div>
            <div v-if="filterable" class="grid grid-cols-2 gap-3">
              <UiField v-slot="{ id, describedby }" :label="t('observe.dashboard.filter.service')" :optional="!serviceNeeded" :error="touched && serviceNeeded && !form.draft.filters.service.trim() ? t('form.required') : null" :hint="signal !== 'metrics' && form.source.type === 'host' ? t('observe.dashboard.filter.hostHint') : undefined"><input :id="id" v-model="form.draft.filters.service" type="text" class="field" :list="`${id}-l`" autocomplete="off" spellcheck="false" :aria-describedby="describedby" /><datalist :id="`${id}-l`"><option v-for="s in services.data.value ?? []" :key="s.id" :value="s.id">{{ s.name }}</option></datalist></UiField>
              <UiField v-if="form.source.type === 'source' && signal !== 'metrics'" v-slot="{ id }" :label="t('observe.dashboard.filter.environment')" optional><input :id="id" v-model="form.draft.filters.environment" type="text" class="field" autocomplete="off" spellcheck="false" /></UiField>
              <UiField v-if="signal !== 'metrics'" v-slot="{ id }" :label="t('observe.dashboard.filter.text')" optional><input :id="id" v-model="form.draft.filters.text" type="text" class="field" autocomplete="off" /></UiField>
              <UiCheck v-if="signal === 'logs' || signal === 'traces'" class="self-end pb-1" :model-value="form.draft.filters.onlyErrors" :label="t('observe.dashboard.filter.onlyErrors')" @update:model-value="form.draft.filters.onlyErrors = $event === true" />
            </div>
          </template>
          <UiError v-if="listError" :error="listError" inline />
          <UiField v-slot="{ id }" :label="t('observe.dashboard.title')" :error="touched && !title ? t('form.required') : null"><input :id="id" v-model="form.title" type="text" class="field" autocomplete="off" :placeholder="suggested" /></UiField>
          <UiField v-slot="{ id }" :label="t('observe.dashboard.linkedHost')" :hint="t('observe.dashboard.linkedHostHint')"><RefPicker :id="id" v-model="linked" only="host" :none="ownHost ? t('observe.dashboard.sameHost', { name: ownHost }) : t('observe.dashboard.noHost')" /></UiField>
        </div>
        <section class="flex min-w-0 flex-col" :aria-label="t('observe.dashboard.preview')">
          <div class="mb-1 flex h-7 items-center gap-2"><h3 class="flex-1 text-xs font-medium text-muted">{{ t("observe.dashboard.preview") }}</h3><UiSpinner v-if="preview.busy.value" :size="13" /><button type="button" class="btn" :disabled="!prepared?.ok && reviewed" @click="show"><Play :size="12" aria-hidden="true" />{{ t("observe.dashboard.runPreview") }}</button></div>
          <div class="h-72 overflow-hidden rounded-md border border-line p-2">
            <p v-if="blocked" class="grid h-full place-items-center px-4 text-center text-muted">{{ blocked }}</p>
            <UiError v-else-if="preview.error.value" class="max-h-full overflow-auto" :error="preview.error.value" inline />
            <div v-else-if="preview.loaded.value" class="h-full" :class="(outdated || preview.busy.value) && 'opacity-55'"><WidgetView :kind="form.kind" :result="preview.loaded.value.result" :range="preview.loaded.value.range" :label="title || t('observe.dashboard.preview')" :preset="query.preset" /></div>
            <p v-else class="grid h-full place-items-center px-4 text-center text-muted">{{ t(preview.busy.value ? "observe.dashboard.loading" : "observe.dashboard.previewHint") }}</p>
          </div>
        </section>
      </div>
      <UiError v-if="saveError" class="mt-4" :error="saveError" inline />
    </form>
    <template #footer>
      <p v-if="touched && !complete && blocked" class="flex-1 text-xs text-danger" role="alert">{{ blocked }}</p>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="widget-form" class="btn btn-primary" :disabled="savingNow">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
