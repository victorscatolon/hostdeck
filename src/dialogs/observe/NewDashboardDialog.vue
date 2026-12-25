<script setup lang="ts">
import { Activity, Database, LayoutDashboard, Server } from "@lucide/vue";
import { computed, onBeforeUnmount, reactive, ref } from "vue";
import { useI18n } from "vue-i18n";
import RefPicker from "@/components/observe/RefPicker.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import { opCancel } from "@/ipc/commands";
import { isCode } from "@/lib/errors";
import { newId } from "@/lib/layout";
import { catalogOf, createDashboard, newDashboard, openDashboard } from "@/lib/observe/dashboards";
import { capabilitiesFor, loadCapabilities } from "@/lib/observe/explore-query";
import { newSource } from "@/lib/observe/source-kinds";
import { sourceHost, sourceName } from "@/lib/observe/sources";
import { CHECK_PRESETS, databasePlan, HOST_PRESETS, hostPlan, servicePlan, TEMPLATES, type Plan, type Template } from "@/lib/observe/templates";
import { useSubmit } from "@/lib/use-form";
import { useEntities } from "@/stores/entities";
import { useUi } from "@/stores/ui";

const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const entities = useEntities();
const ui = useUi();
const { busy, error, submit } = useSubmit();
const ICONS = { empty: LayoutDashboard, host: Server, service: Activity, database: Database };
const template = ref<Template>("empty");
const touched = ref(false);
const form = reactive({ name: "", host: null as SourceRef | null, database: null as SourceRef | null, check: null as SourceRef | null, telemetry: null as SourceRef | null, service: "" });
void loadCapabilities().catch(ui.fail);

const isCheck = (ref: SourceRef) => ref.type === "source" && entities.sourceById.get(ref.sourceId)?.kind === "httpCheck";
const suggested = computed(() => (template.value === "host" ? sourceName(form.host) : template.value === "database" ? sourceName(form.database) : template.value === "service" ? form.service.trim() || sourceName(form.check) : null) ?? "");
const name = computed(() => form.name.trim() || suggested.value);
const problem = computed(() => {
  if (template.value === "host" && !form.host) return "source";
  if (template.value === "database" && !form.database) return "source";
  if (template.value === "service" && !form.check && !form.telemetry) return "source";
  return name.value ? null : "name";
});
const title = (key: string) => t(`observe.dashboard.${key}`);

let current: string | null = null;
/** What the source has. A host that does not answer now gets the whole template: its widgets say what is missing. */
async function presetsOf(source: SourceRef, fallback: ReadonlySet<string> | null): Promise<ReadonlySet<string>> {
  current = newId();
  try {
    return new Set((await catalogOf(source, "presets", current)).map((i) => i.id));
  } catch (e) {
    if (!fallback || isCode(e, "vaultLocked")) throw e;
    return fallback;
  } finally {
    current = null;
  }
}
async function plan(): Promise<Plan> {
  if (template.value === "host") return hostPlan(form.host!, await presetsOf(form.host!, HOST_PRESETS), title, sourceHost(form.host));
  if (template.value === "database") return databasePlan(form.database!, await presetsOf(form.database!, null), title, sourceHost(form.database));
  if (template.value === "empty") return { widgets: [], variables: [] };
  const { check, telemetry, service } = form;
  await loadCapabilities();
  return servicePlan({ check, checkPresets: check ? await presetsOf(check, CHECK_PRESETS) : new Set(), telemetry, telemetryPresets: telemetry && capabilitiesFor(telemetry)?.services ? await presetsOf(telemetry, new Set()) : new Set(), signals: capabilitiesFor(telemetry)?.signals ?? [], service: service.trim(), hostId: sourceHost(telemetry) ?? sourceHost(check) }, title);
}
let gone = false;
onBeforeUnmount(() => {
  gone = true;
  if (current) void opCancel(current).catch(() => undefined);
});
const create = () => {
  touched.value = true;
  if (problem.value) return;
  void submit(async () => {
    const { widgets, variables } = await plan();
    if (gone) return;
    const saved = await createDashboard({ ...newDashboard(), name: name.value, variables }, widgets);
    emit("close");
    openDashboard(saved.id);
  });
};
</script>
<template>
  <UiDialog :title="t('observe.dashboard.new')" :width="580" @close="emit('close')">
    <form id="dashboard-form" class="flex flex-col gap-4" novalidate @submit.prevent="create">
      <fieldset>
        <legend class="mb-1 text-xs font-medium text-muted">{{ t("observe.dashboard.startFrom") }}</legend>
        <div class="grid grid-cols-2 gap-2">
          <label v-for="k in TEMPLATES" :key="k" class="flex items-start gap-2.5 rounded-md border px-3 py-2.5 has-focus-visible:outline-2 has-focus-visible:outline-offset-1 has-focus-visible:outline-accent" :class="template === k ? 'border-accent bg-accent-soft' : 'border-line bg-raised hover:bg-hover'">
            <input v-model="template" type="radio" name="template" class="sr-only" :value="k" />
            <component :is="ICONS[k]" :size="18" :stroke-width="1.5" class="mt-px shrink-0 text-muted" aria-hidden="true" />
            <span class="min-w-0"><span class="block font-semibold">{{ t(`observe.dashboard.template.${k}`) }}</span><span class="block text-xs text-muted">{{ t(`observe.dashboard.templateBody.${k}`) }}</span></span>
          </label>
        </div>
      </fieldset>
      <UiField v-if="template === 'host'" v-slot="{ id }" :label="t('observe.source.host')" :error="touched && problem === 'source' ? t('form.required') : null"><RefPicker :id="id" v-model="form.host" only="host" :placeholder="t('observe.source.choose')" /></UiField>
      <UiField v-else-if="template === 'database'" v-slot="{ id }" :label="t('observe.source.database')" :error="touched && problem === 'source' ? t('form.required') : null"><RefPicker :id="id" v-model="form.database" only="database" :placeholder="t('observe.source.choose')" /></UiField>
      <div v-else-if="template === 'service'" class="flex flex-col gap-3">
        <UiField v-slot="{ id }" :label="t('observe.dashboard.checkSource')" optional :hint="t('observe.dashboard.checkHint')">
          <div class="flex gap-2"><RefPicker :id="id" v-model="form.check" only="source" :keep="isCheck" :none="t('observe.dashboard.noCheck')" /><button type="button" class="btn" @click="ui.open('observeSource', { value: newSource('httpCheck') })">{{ t("observe.dashboard.newCheck") }}</button></div>
        </UiField>
        <UiField v-slot="{ id }" :label="t('observe.dashboard.telemetrySource')" optional :error="touched && problem === 'source' ? t('observe.dashboard.oneSource') : null"><RefPicker :id="id" v-model="form.telemetry" :signals="['logs', 'errors']" :none="t('observe.dashboard.noTelemetry')" /></UiField>
        <UiField v-if="form.telemetry" v-slot="{ id }" :label="t('observe.dashboard.filter.service')" :hint="t(form.telemetry.type === 'host' ? 'observe.dashboard.filter.hostHint' : 'observe.dashboard.serviceHint')"><input :id="id" v-model="form.service" type="text" class="field" autocomplete="off" spellcheck="false" /></UiField>
      </div>
      <UiField v-slot="{ id, invalid }" :label="t('common.name')" :error="touched && problem === 'name' ? t('form.required') : null"><input :id="id" v-model="form.name" type="text" class="field" autocomplete="off" :placeholder="suggested" :aria-invalid="invalid" /></UiField>
      <UiError v-if="error" :error="error" inline />
    </form>
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="dashboard-form" class="btn btn-primary" :disabled="busy"><UiSpinner v-if="busy" :size="13" />{{ t("observe.dashboard.create") }}</button>
    </template>
  </UiDialog>
</template>
