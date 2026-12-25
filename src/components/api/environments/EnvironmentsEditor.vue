<script setup lang="ts">
import { save } from "@tauri-apps/plugin-dialog";
import { Copy, Download, FileInput, Globe, Plus, Trash2 } from "@lucide/vue";
import { computed, ref, shallowReactive, watch } from "vue";
import { useI18n } from "vue-i18n";
import EnvBadge from "@/components/EnvBadge.vue";
import type { MenuItem } from "@/components/ui/types";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import ApiError from "@/components/api/fields/ApiError.vue";
import UiField from "@/components/ui/UiField.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { ApiEnvironment } from "@/ipc/bindings/ApiEnvironment";
import type { Environment } from "@/ipc/bindings/Environment";
import { apiEnvironmentExport } from "@/ipc/commands";
import { importApis } from "@/lib/api/collections/actions";
import { newApiEnvironment } from "@/lib/api/collections/defaults";
import { fileName } from "@/lib/api/collections/formats";
import { localChanges, sameValue, tidyVariables, type LocalValues } from "@/lib/api/collections/variables";
import { failApi } from "@/lib/api/errors";
import { envOptions } from "@/lib/options";
import { useSubmit } from "@/lib/use-form";
import { GLOBALS, useApi } from "@/stores/api";
import { useUi } from "@/stores/ui";
import VariableTable from "./VariableTable.vue";

/** Environments and globals: one at a time, saved only on request. Edits stay while moving between them. */
const props = defineProps<{ collectionId: string | null; environmentId?: string }>();
const { t } = useI18n();
const api = useApi();
const ui = useUi();
const { busy, error, submit } = useSubmit();
const envs = envOptions();

interface Draft {
  value: ApiEnvironment;
  local: LocalValues;
}
const NEW = "";
const drafts = shallowReactive(new Map<string, Draft>());
/** Values of this computer belong to a collection. */
const localFor = ref(props.collectionId ?? api.collections[0]?.id ?? "");
const groups = computed(() => {
  const list = api.environments.filter((e) => !e.global);
  const owned = api.collections.map((c) => ({ id: c.id, label: c.name, items: list.filter((e) => e.collectionId === c.id) }));
  return [
    { id: "", label: t("api.shell.environment.everywhere"), items: list.filter((e) => e.collectionId === null || !api.collectionById.has(e.collectionId)) },
    ...owned.filter((g) => g.items.length && (props.collectionId === null || g.id === props.collectionId)),
  ];
});
const all = computed(() => groups.value.flatMap((g) => g.items));
const chosen = ref(props.environmentId ?? all.value[0]?.id ?? GLOBALS);
const saved = computed<ApiEnvironment | undefined>(() => (chosen.value === GLOBALS ? (api.globals ?? { ...newApiEnvironment(), id: GLOBALS, global: true, name: GLOBALS }) : api.environmentById.get(chosen.value)));
/** Collection whose values of this computer are shown. */
const owner = computed(() => saved.value?.collectionId ?? current.value?.value.collectionId ?? localFor.value);
const savedLocal = computed<LocalValues>(() => (chosen.value === NEW || !owner.value ? {} : (api.localOf(owner.value).values[chosen.value] ?? {})));
const draft = computed(() => drafts.get(chosen.value));
const current = computed<Draft | undefined>(() => drafts.get(chosen.value) ?? (saved.value && { value: saved.value, local: chosen.value === NEW ? {} : (api.localOf(saved.value.collectionId ?? localFor.value).values[chosen.value] ?? {}) }));
// One deleted elsewhere gives way to the first of the list.
watch(current, (now) => now || (chosen.value = all.value[0]?.id ?? GLOBALS));

function edit(patch: Partial<Draft>) {
  if (!current.value) return;
  const next = { ...current.value, ...patch };
  const same = chosen.value !== NEW && sameJson(next.value, saved.value) && sameJson(next.local, savedLocal.value);
  if (same) drafts.delete(chosen.value);
  else drafts.set(chosen.value, next);
}
const sameJson = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
const change = (patch: Partial<ApiEnvironment>) => current.value && edit({ value: { ...current.value.value, ...patch } });
const invalid = computed(() => !current.value?.value.global && !current.value?.value.name.trim());

function create(value = newApiEnvironment(null)) {
  drafts.set(NEW, { value: { ...value, id: NEW, name: value.name || t("api.shell.environment.new") }, local: {} });
  chosen.value = NEW;
}
const bring = () => importApis({ environments: true, collectionId: props.collectionId ?? undefined, done: ([first]) => first && (chosen.value = first) });
const duplicate = (e: ApiEnvironment) =>
  // Secrets belong to a single record: the copy asks for its own.
  create({ ...e, name: t("common.copyOf", { name: e.name }), variables: e.variables.map((v) => (v.secret && !v.value.credential ? { ...v, value: { value: "", secretId: null, credential: null } } : v)) });
function discard() {
  drafts.delete(chosen.value);
  error.value = null;
}
async function store() {
  const now = draft.value;
  if (!now || invalid.value) return;
  const id = chosen.value;
  await submit(async () => {
    const variables = tidyVariables(now.value.variables);
    const result = await api.saveEnvironment({ ...now.value, name: now.value.name.trim(), variables });
    const collectionId = result.collectionId ?? localFor.value;
    if (collectionId) for (const c of localChanges(savedLocal.value, now.local, variables)) await api.setLocalValue(collectionId, result.id, c.key, c.value, c.secret);
    drafts.delete(id);
    if (chosen.value === id) chosen.value = result.id;
  });
}
async function remove(e: ApiEnvironment) {
  if (!(await ui.confirm({ title: t("api.shell.environment.deleteTitle", { name: e.name }), body: t("api.shell.environment.deleteBody"), confirmLabel: t("common.delete"), danger: true }))) return;
  try {
    await api.removeEnvironment(e.id);
    drafts.delete(e.id);
  } catch (err) {
    failApi(err);
  }
}
async function exportTo(e: ApiEnvironment, secrets: boolean) {
  if (secrets && !(await ui.confirm({ title: t("api.shell.export.secretsTitle"), body: t("api.shell.export.secretsBody"), confirmLabel: t("api.shell.export.withSecrets"), danger: true }))) return;
  const path = await save({ defaultPath: `${fileName(e.global ? t("api.shell.environment.globals") : e.name)}.postman_${e.global ? "globals" : "environment"}.json` });
  if (!path) return;
  try {
    const { notes } = await apiEnvironmentExport(e.id, path, secrets);
    ui.ok(t("api.shell.export.done"), notes.length ? t("api.shell.export.secretsLeft", { n: notes.length }, notes.length) : undefined);
  } catch (err) {
    failApi(err);
  }
}
const exportItems = (e: ApiEnvironment): MenuItem[] => [
  { label: t("api.shell.export.withoutSecrets"), run: () => void exportTo(e, false) },
  { label: `${t("api.shell.export.withSecrets")}…`, run: () => void exportTo(e, true) },
];
const owners = computed(() => [{ value: "", label: t("api.shell.environment.everywhere") }, ...api.collections.map((c) => ({ value: c.id, label: c.name }))]);
const collections = computed(() => api.collections.map((c) => ({ value: c.id, label: c.name })));
async function switchOwner(id: string) {
  if (draft.value && !sameValueMap(draft.value.local, savedLocal.value) && !(await mayDiscard())) return;
  // The values shown are those of the other collection now; what else was edited stays.
  const kept = draft.value?.value;
  localFor.value = id;
  if (kept) drafts.set(chosen.value, { value: kept, local: savedLocal.value });
}
const sameValueMap = (a: LocalValues, b: LocalValues) => Object.keys({ ...a, ...b }).every((k) => sameValue(a[k], b[k]));
const mayDiscard = () => ui.confirm({ title: t("api.shell.environment.discardTitle"), body: t("api.shell.environment.discardBody"), confirmLabel: t("api.shell.discard"), danger: true });
const dirty = computed(() => drafts.size > 0);
defineExpose({ canClose: async () => !dirty.value || (await mayDiscard()) });
</script>
<template>
  <div class="@container flex h-full min-h-0">
    <nav class="flex w-48 shrink-0 flex-col border-r border-line bg-panel" :aria-label="t('api.shell.environment.list')">
      <div class="flex h-9 shrink-0 items-center pl-3 pr-1.5">
        <h2 class="flex-1 text-xs font-semibold text-muted">{{ t("api.shell.environment.list") }}</h2>
        <IconButton :icon="FileInput" :size="14" :label="t('api.shell.import.environments')" @click="bring" />
        <IconButton :icon="Plus" :size="14" :label="t('api.shell.environment.new')" @click="create({ ...newApiEnvironment(collectionId) })" />
      </div>
      <div class="min-h-0 flex-1 overflow-y-auto px-1.5 pb-3">
        <button type="button" class="env-row" :aria-current="chosen === GLOBALS ? 'true' : undefined" @click="chosen = GLOBALS">
          <Globe :size="13" class="shrink-0 text-faint" aria-hidden="true" /><span class="min-w-0 flex-1 truncate">{{ t("api.shell.environment.globals") }}</span>
          <span v-if="drafts.has(GLOBALS)" class="dot" role="img" :aria-label="t('api.shell.unsaved')" />
        </button>
        <template v-for="g in groups" :key="g.id">
          <h3 v-if="g.items.length" class="truncate px-1.5 pb-0.5 pt-3 text-2xs text-faint">{{ g.label }}</h3>
          <button v-for="e in g.items" :key="e.id" type="button" class="env-row" :aria-current="chosen === e.id ? 'true' : undefined" @click="chosen = e.id">
            <span class="min-w-0 flex-1 truncate" :title="e.name">{{ e.name }}</span>
            <span v-if="drafts.has(e.id)" class="dot" role="img" :aria-label="t('api.shell.unsaved')" />
            <EnvBadge :env="e.environment" />
          </button>
        </template>
        <button v-if="drafts.has(NEW)" type="button" class="env-row mt-3" :aria-current="chosen === NEW ? 'true' : undefined" @click="chosen = NEW">
          <span class="min-w-0 flex-1 truncate">{{ drafts.get(NEW)!.value.name }}</span><span class="dot" role="img" :aria-label="t('api.shell.unsaved')" />
        </button>
      </div>
    </nav>
    <form v-if="current" class="flex min-w-0 flex-1 flex-col" @submit.prevent="store">
      <div v-if="current.value.environment === 'production'" class="prod-strip" />
      <div class="min-h-0 flex-1 overflow-y-auto px-4 py-3">
        <div v-if="current.value.global" class="mb-3">
          <h2 class="font-semibold">{{ t("api.shell.environment.globals") }}</h2>
          <p class="mt-0.5 text-muted">{{ t("api.shell.environment.globalsBody") }}</p>
        </div>
        <div v-else class="mb-4 grid grid-cols-1 gap-3 @2xl:grid-cols-3">
          <UiField v-slot="{ id }" :label="t('common.name')" :error="invalid ? t('form.required') : null"><input :id="id" :value="current.value.name" type="text" class="field" autocomplete="off" @input="change({ name: ($event.target as HTMLInputElement).value })" /></UiField>
          <UiField v-slot="{ id }" :label="t('api.shell.environment.mark')"><UiSelect :id="id" :model-value="current.value.environment" :options="envs" @update:model-value="change({ environment: $event as Environment })" /></UiField>
          <UiField v-slot="{ id }" :label="t('api.shell.environment.availableIn')"><UiSelect :id="id" :model-value="current.value.collectionId ?? ''" :options="owners" @update:model-value="change({ collectionId: $event || null })" /></UiField>
        </div>
        <VariableTable
          :key="chosen"
          :label="t('api.shell.variables.title')"
          :model-value="current.value.variables"
          :local="owner ? current.local : undefined"
          @update:model-value="change({ variables: $event })"
          @update:local="edit({ local: $event ?? {} })"
        />
        <div v-if="owner" class="mt-2 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-faint">
          <span class="max-w-[62ch]">{{ t("api.shell.variables.localHint") }}</span>
          <span v-if="collections.length > 1 && !current.value.collectionId" class="flex items-center gap-1.5">
            {{ t("api.shell.variables.localFor") }}<UiSelect class="w-44!" quiet :model-value="localFor" :options="collections" :label="t('api.shell.variables.localFor')" @update:model-value="switchOwner" />
          </span>
        </div>
        <ApiError v-if="error" class="mt-3" :error="error" />
      </div>
      <footer class="flex h-11 shrink-0 items-center gap-1 border-t border-line px-3">
        <template v-if="saved && chosen !== NEW">
          <IconButton v-if="!saved.global" :icon="Copy" :size="14" :label="t('common.duplicate')" @click="duplicate(saved)" />
          <UiMenu :items="exportItems(saved)"><IconButton :icon="Download" :size="14" :label="t('api.shell.menu.export')" /></UiMenu>
          <IconButton v-if="!saved.global" :icon="Trash2" :size="14" :label="t('common.delete')" @click="remove(saved)" />
        </template>
        <span class="flex-1" />
        <button type="button" class="btn" :disabled="!draft || busy" @click="discard">{{ t("api.shell.discard") }}</button>
        <button type="submit" class="btn btn-primary" :disabled="!draft || invalid || busy">{{ t("common.save") }}</button>
      </footer>
    </form>
    <UiEmpty v-else :icon="Globe" :title="t('api.shell.environment.empty')" />
  </div>
</template>
<style scoped>
.env-row {
  display: flex;
  align-items: center;
  gap: 6px;
  width: 100%;
  height: 28px;
  padding: 0 6px;
  border-radius: 3px;
  text-align: left;
}
.env-row:hover {
  background: var(--hover);
}
.env-row[aria-current="true"] {
  background: var(--accent-soft);
  font-weight: 500;
}
.env-row:focus-visible {
  outline-offset: -2px;
}
.dot {
  width: 6px;
  height: 6px;
  flex-shrink: 0;
  border-radius: 50%;
  background: var(--accent);
}
</style>
