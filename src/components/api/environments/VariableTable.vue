<script setup lang="ts">
import { List, Lock, LockOpen, TextCursorInput, Trash2 } from "@lucide/vue";
import { computed, nextTick, ref } from "vue";
import { useI18n } from "vue-i18n";
import SecretField from "@/components/api/fields/SecretField.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiField from "@/components/ui/UiField.vue";
import type { ApiValue } from "@/ipc/bindings/ApiValue";
import type { ApiVariable } from "@/ipc/bindings/ApiVariable";
import { newApiValue, newApiVariable } from "@/lib/api/collections/defaults";
import { isStored, repeatedNames, variablesFromText, variablesToText, type LocalValues } from "@/lib/api/collections/variables";
import { useUi } from "@/stores/ui";

const model = defineModel<ApiVariable[]>({ required: true });
/** Values of this computer, by name. Without it, the column is not shown. */
const local = defineModel<LocalValues | undefined>("local", { default: undefined });
defineProps<{ label: string }>();
const { t } = useI18n();
const ui = useUi();
const box = ref<HTMLElement | null>(null);
const text = ref<string | null>(null);

/** One more row, always empty, to write in. */
const rows = computed(() => [...model.value, newApiVariable()]);
const real = (i: number) => i < model.value.length;
const repeated = computed(() => repeatedNames(model.value));
function update(i: number, patch: Partial<ApiVariable>) {
  const next = [...model.value];
  if (real(i)) next[i] = { ...next[i], ...patch };
  else next.push({ ...newApiVariable(), ...patch });
  model.value = next;
}
/** The value of this computer follows the new name. */
function rename(i: number, key: string) {
  const before = model.value[i]?.key;
  update(i, { key });
  if (!local.value || !before || !(before in local.value) || key in local.value || model.value.some((v, at) => at !== i && v.key === before)) return;
  const { [before]: value, ...rest } = local.value;
  local.value = { ...rest, [key]: value };
}
async function remove(i: number) {
  const { key } = model.value[i];
  opened.value = null;
  model.value = model.value.filter((_, at) => at !== i);
  if (local.value && key in local.value) setLocal(key, null);
  await nextTick();
  box.value?.querySelector<HTMLElement>(`[data-row="${Math.min(i, rows.value.length - 1)}"] input[data-name]`)?.focus();
}
function setLocal(key: string, value: ApiValue | null) {
  const rest = Object.entries(local.value ?? {}).filter(([k]) => k !== key);
  local.value = Object.fromEntries(value ? [...rest, [key, value]] : rest);
}
async function toggleSecret(i: number) {
  const v = model.value[i];
  if (!v.secret) {
    opened.value = i;
    return update(i, { secret: true });
  }
  // What is in the vault does not come back to the table by itself.
  if (isStored(v.value) && !(await ui.confirm({ title: t("api.shell.variables.showTitle", { name: v.key }), body: t("api.shell.variables.showBody"), confirmLabel: t("api.shell.variables.notSecret") }))) return;
  if (isStored(local.value?.[v.key] ?? newApiValue())) setLocal(v.key, null);
  opened.value = null;
  update(i, { secret: false, value: isStored(v.value) ? newApiValue() : v.value });
}
function applyText() {
  if (text.value !== null) model.value = variablesFromText(text.value, model.value);
  text.value = null;
}
/** Row of the secret being edited. */
const opened = ref<number | null>(null);
const toggle = (i: number) => (opened.value = opened.value === i ? null : i);
const filled = (v: ApiValue | undefined) => !!v && (v.value !== "" || isStored(v));
const target = (e: Event) => (e.target as HTMLInputElement).value;
</script>
<template>
  <div ref="box" class="@container min-w-0">
    <div class="mb-1 flex h-7 items-center gap-2">
      <h3 class="text-xs font-semibold text-muted">{{ label }}</h3>
      <span class="flex-1" />
      <button v-if="text === null" type="button" class="btn btn-quiet h-6! px-2! text-xs text-muted" @click="text = variablesToText(model)"><TextCursorInput :size="13" aria-hidden="true" />{{ t("api.shell.variables.bulk") }}</button>
      <button v-else type="button" class="btn btn-quiet h-6! px-2! text-xs text-muted" @click="applyText"><List :size="13" aria-hidden="true" />{{ t("api.shell.variables.table") }}</button>
    </div>
    <template v-if="text !== null">
      <textarea v-model="text" rows="10" class="field font-mono text-xs" spellcheck="false" :aria-label="label" @blur="model = variablesFromText(text!, model)" />
      <p class="mt-1 text-xs text-faint">{{ t("api.shell.variables.bulkHint") }}</p>
    </template>
    <div v-else role="table" :aria-label="label" class="rounded-md border border-line" :class="local ? 'with-local' : ''">
      <div role="row" class="vars-row bg-panel text-xs text-muted">
        <span role="columnheader"><span class="sr-only">{{ t("api.shell.variables.enabled") }}</span></span>
        <span role="columnheader">{{ t("common.name") }}</span>
        <span role="columnheader">{{ t(local ? "api.shell.variables.shared" : "api.shell.variables.value") }}</span>
        <span v-if="local" role="columnheader" :title="t('api.shell.variables.localHint')">{{ t("api.shell.variables.local") }}</span>
        <span role="columnheader" class="vars-description">{{ t("api.shell.variables.description") }}</span>
        <span role="columnheader"><span class="sr-only">{{ t("api.shell.variables.actions") }}</span></span>
      </div>
      <template v-for="(v, i) in rows" :key="i">
      <div role="row" :data-row="i" class="vars-row border-t border-line" :class="real(i) && !v.enabled && 'text-muted'">
        <span role="cell" class="grid place-items-center"><UiCheck v-if="real(i)" :model-value="v.enabled" :aria-label="t('api.shell.variables.enable', { name: v.key })" @update:model-value="update(i, { enabled: $event === true })" /></span>
        <span role="cell">
          <input data-name :value="v.key" type="text" class="cell font-mono" autocomplete="off" spellcheck="false" :class="repeated.has(v.key.trim()) && 'text-danger'" :title="repeated.has(v.key.trim()) ? t('api.shell.variables.repeated') : undefined" :placeholder="real(i) ? undefined : t('api.shell.variables.add')" :aria-label="t('common.name')" :aria-invalid="repeated.has(v.key.trim())" @input="rename(i, target($event))" />
        </span>
        <span role="cell">
          <button v-if="v.secret || isStored(v.value)" type="button" class="cell truncate text-left font-mono" :class="!filled(v.value) && 'text-faint'" :aria-expanded="opened === i" :aria-label="t('api.shell.variables.valueOf', { name: v.key })" @click="toggle(i)">{{ filled(v.value) ? "••••••••" : t("credential.noValue") }}</button>
          <input v-else :value="v.value.value" type="text" class="cell font-mono" autocomplete="off" spellcheck="false" :aria-label="t('api.shell.variables.valueOf', { name: v.key })" @input="update(i, { value: newApiValue(target($event)) })" />
        </span>
        <span v-if="local" role="cell">
          <template v-if="v.key.trim()">
            <button v-if="v.secret" type="button" class="cell truncate text-left font-mono" :class="!filled(local[v.key]) && 'text-faint'" :aria-expanded="opened === i" :aria-label="t('api.shell.variables.localOf', { name: v.key })" @click="toggle(i)">{{ filled(local[v.key]) ? "••••••••" : t("api.shell.variables.sameAsShared") }}</button>
            <input v-else :value="local[v.key]?.value ?? ''" type="text" class="cell font-mono" autocomplete="off" spellcheck="false" :placeholder="t('api.shell.variables.sameAsShared')" :aria-label="t('api.shell.variables.localOf', { name: v.key })" @input="setLocal(v.key, target($event) ? newApiValue(target($event)) : null)" />
          </template>
        </span>
        <span role="cell" class="vars-description"><input :value="v.description" type="text" class="cell" :aria-label="t('api.shell.variables.description')" @input="update(i, { description: target($event) })" /></span>
        <span role="cell" class="flex items-center justify-end pr-0.5">
          <template v-if="real(i)">
            <IconButton class="size-6!" :icon="v.secret ? Lock : LockOpen" :size="13" :on="v.secret" :aria-pressed="v.secret" :label="t(v.secret ? 'api.shell.variables.notSecret' : 'api.shell.variables.secret')" @click="toggleSecret(i)" />
            <IconButton class="size-6!" :icon="Trash2" :size="13" :label="t('common.removeItem', { name: v.key })" @click="remove(i)" />
          </template>
        </span>
      </div>
      <!-- A secret has more controls than a cell can hold. -->
      <div v-if="opened === i && (v.secret || isStored(v.value))" role="row" class="border-t border-line bg-panel">
        <div role="cell" class="grid grid-cols-1 gap-3 py-2.5 pl-9 pr-3 @lg:grid-cols-2">
          <UiField v-slot="{ id }" :label="t(local ? 'api.shell.variables.shared' : 'api.shell.variables.value')"><SecretField :id="id" :model-value="v.value" @update:model-value="update(i, { value: $event })" /></UiField>
          <UiField v-if="local && v.key.trim()" v-slot="{ id }" :label="t('api.shell.variables.local')"><SecretField :id="id" :model-value="local[v.key] ?? newApiValue()" :placeholder="t('api.shell.variables.sameAsShared')" @update:model-value="setLocal(v.key, filled($event) ? $event : null)" /></UiField>
        </div>
      </div>
      </template>
    </div>
  </div>
</template>
<style scoped>
.vars-row {
  display: grid;
  grid-template-columns: 30px minmax(0, 1fr) minmax(0, 1.5fr) 56px;
  align-items: center;
  min-height: 30px;
}
.with-local .vars-row {
  grid-template-columns: 30px minmax(0, 1fr) minmax(0, 1.3fr) minmax(0, 1.3fr) 56px;
}
.vars-description {
  display: none;
}
@container (min-width: 760px) {
  .vars-row {
    grid-template-columns: 30px minmax(0, 1fr) minmax(0, 1.5fr) minmax(0, 1.2fr) 56px;
  }
  .with-local .vars-row {
    grid-template-columns: 30px minmax(0, 1fr) minmax(0, 1.4fr) minmax(0, 1.4fr) minmax(0, 1.2fr) 56px;
  }
  .vars-description {
    display: block;
  }
}
.vars-row > :not(:first-child, :last-child) {
  min-width: 0;
  padding: 1px 6px;
}
.cell {
  width: 100%;
  height: 26px;
  background: transparent;
  font-size: 12px;
  text-overflow: ellipsis;
}
.cell:not(.font-mono) {
  font-size: 13px;
}
.cell:focus-visible {
  outline-offset: 1px;
  border-radius: 2px;
}
</style>
