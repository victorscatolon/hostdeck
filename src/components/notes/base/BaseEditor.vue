<script setup lang="ts">
import { ArrowDown, ArrowUp, Plus, Trash2, X } from "@lucide/vue";
import { computed, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiField from "@/components/ui/UiField.vue";
import UiMenu from "@/components/ui/UiMenu.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { SelectOption } from "@/components/ui/types";
import type { NoteProperty } from "@/ipc/bindings/NoteProperty";
import { notesProperties } from "@/ipc/commands";
import { BaseFile, type SortKey } from "@/lib/notes/base/edit";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";
import BaseFilters from "./BaseFilters.vue";

/** Changes the common parts of a base without writing YAML. */
const props = defineProps<{ source: string; notebookId: string }>();
const emit = defineEmits<{ change: [source: string] }>();
const view = defineModel<number>("view", { required: true });
const { t } = useI18n();
const notes = useNotes();
const file = computed(() => BaseFile.parse(props.source));
const views = computed(() => file.value?.views ?? []);
const current = computed(() => views.value[view.value] ?? views.value[0]);

const found = shallowRef<NoteProperty[]>([]);
watch([() => props.notebookId, () => notes.changes], () => notesProperties(props.notebookId).then((list) => (found.value = list), useUi().fail), { immediate: true });
const FILE = ["name", "path", "folder", "ext", "size", "ctime", "mtime", "tags", "links", "backlinks"] as const;
const properties = computed(() => [
  ...FILE.map((n) => ({ value: `file.${n}`, label: t(`notes.base.fileProps.${n}`) })),
  ...(file.value?.formulas ?? []).map((n) => ({ value: `formula.${n}`, label: t("notes.base.formula", { name: n }) })),
  ...found.value.map((p) => ({ value: `note.${p.name}`, label: p.name })),
]);
const labelOf = (id: string) => properties.value.find((p) => p.value === id)?.label ?? id.replace(/^note\./, "");
const withCurrent = (id: string) => (properties.value.some((p) => p.value === id) ? properties.value : [{ value: id, label: labelOf(id) }, ...properties.value]);
const kindOf = (id: string) => (id.startsWith("note.") ? found.value.find((p) => p.name === id.slice(5))?.kind : undefined);

/** Always over a fresh reading: a document that was edited is not reused after an outside change. */
function change(edit: (f: BaseFile, at: number) => void) {
  const f = BaseFile.parse(props.source);
  if (!f) return;
  edit(f, Math.min(view.value, Math.max(0, f.views.length - 1)));
  emit("change", f.toString());
}
const kinds = computed(() => {
  const known: SelectOption[] = (["table", "cards", "list"] as const).map((k) => ({ value: k, label: t(`notes.base.kinds.${k}`) }));
  const kind = current.value?.kind ?? "table";
  return known.some((k) => k.value === kind) ? known : [...known, { value: kind, label: kind }];
});
function rename(e: Event) {
  const input = e.target as HTMLInputElement;
  const name = input.value.trim();
  if (name) change((f, at) => f.setView(at, "name", name));
  else input.value = current.value?.name ?? "";
}
function addView() {
  const taken = new Set(views.value.map((v) => v.name));
  let n = Math.max(1, views.value.length) + 1;
  while (taken.has(t("notes.base.newView", { n }))) n++;
  change((f) => f.addView("table", t("notes.base.newView", { n })));
  view.value = views.value.length;
}
const columns = computed(() => file.value?.columns(view.value) ?? []);
const addColumn = (id: string) => change((f, at) => f.setColumns(at, [...(columns.value.length ? columns.value : ["file.name"]), id]));
const addable = computed(() => properties.value.filter((p) => !columns.value.includes(p.value)).map((p) => ({ label: p.label, run: () => addColumn(p.value) })));
function moveColumn(i: number, by: number) {
  const next = [...columns.value];
  next.splice(i + by, 0, ...next.splice(i, 1));
  change((f, at) => f.setColumns(at, next));
}
const dropColumn = (i: number) => change((f, at) => f.setColumns(at, columns.value.filter((_, k) => k !== i)));
const sort = computed(() => file.value?.sorting(view.value) ?? []);
const setSort = (keys: SortKey[]) => change((f, at) => f.setSort(at, keys));
const putSort = (i: number, key: SortKey | null) => setSort(sort.value.flatMap((k, n) => (n !== i ? [k] : key ? [key] : [])));
const group = computed(() => file.value?.group(view.value) ?? null);
const directions = [{ value: "asc", label: t("notes.base.ascending") }, { value: "desc", label: t("notes.base.descending") }];
const image = computed(() => file.value?.image(view.value) ?? "");
</script>
<template>
  <p v-if="!file" class="p-3 text-muted">{{ $t("notes.base.sourceInvalid") }}</p>
  <div v-else class="space-y-5 p-3">
    <section class="space-y-2.5" :aria-label="$t('notes.base.view')">
      <UiField v-slot="{ id }" :label="$t('notes.base.viewName')"><input :id="id" type="text" class="field" :value="current?.name ?? 'Table'" @change="rename" /></UiField>
      <UiField v-slot="{ id }" :label="$t('notes.base.viewKind')"><UiSelect :id="id" :model-value="current?.kind ?? 'table'" :options="kinds" @update:model-value="(k) => change((f, at) => f.setView(at, 'type', k))" /></UiField>
      <UiField v-if="current?.kind === 'cards'" v-slot="{ id }" :label="$t('notes.base.image')"><UiSelect :id="id" :model-value="image" :options="[{ value: '', label: $t('notes.base.noImage') }, ...(image ? withCurrent(image) : properties)]" @update:model-value="(p) => change((f, at) => f.setView(at, 'image', p || null))" /></UiField>
      <div class="flex flex-wrap gap-2">
        <button type="button" class="btn" @click="addView"><Plus :size="13" aria-hidden="true" />{{ $t("notes.base.addView") }}</button>
        <button type="button" class="btn" :disabled="views.length < 2" @click="change((f, at) => f.removeView(at))"><Trash2 :size="13" aria-hidden="true" />{{ $t("notes.base.removeView") }}</button>
      </div>
    </section>
    <BaseFilters :title="$t('notes.base.filtersView')" :filters="file.filters(view)" :properties="properties" :kind-of="kindOf" @change="(mode, list) => change((f, at) => f.setFilters(at, mode, list))" />
    <BaseFilters :title="$t('notes.base.filtersAll')" :filters="file.filters(null)" :properties="properties" :kind-of="kindOf" @change="(mode, list) => change((f) => f.setFilters(null, mode, list))" />
    <fieldset class="min-w-0">
      <legend class="mb-1 font-semibold">{{ $t("notes.base.columns") }}</legend>
      <ul>
        <li v-for="(c, i) in columns" :key="c" class="flex h-7 items-center">
          <span class="min-w-0 flex-1 truncate">{{ labelOf(c) }}</span>
          <IconButton :icon="ArrowUp" :size="13" :label="`${$t('notes.base.moveUp')}: ${labelOf(c)}`" :disabled="i === 0" @click="moveColumn(i, -1)" />
          <IconButton :icon="ArrowDown" :size="13" :label="`${$t('notes.base.moveDown')}: ${labelOf(c)}`" :disabled="i === columns.length - 1" @click="moveColumn(i, 1)" />
          <IconButton :icon="X" :size="13" :label="`${$t('notes.base.removeColumn')}: ${labelOf(c)}`" @click="dropColumn(i)" />
        </li>
      </ul>
      <UiMenu :items="addable"><button type="button" class="btn btn-quiet -ml-2"><Plus :size="13" aria-hidden="true" />{{ $t("notes.base.addColumn") }}</button></UiMenu>
    </fieldset>
    <fieldset class="min-w-0">
      <legend class="mb-1 font-semibold">{{ $t("notes.base.sort") }}</legend>
      <ul class="space-y-1">
        <li v-for="(k, i) in sort" :key="i" class="flex items-center gap-1">
          <UiSelect class="min-w-0 flex-1" :model-value="k.property" :options="withCurrent(k.property)" :label="$t('notes.base.property')" @update:model-value="putSort(i, { ...k, property: $event })" />
          <UiSelect class="w-32! shrink-0" :model-value="k.desc ? 'desc' : 'asc'" :options="directions" :label="$t('notes.base.sort')" @update:model-value="putSort(i, { ...k, desc: $event === 'desc' })" />
          <IconButton :icon="X" :size="13" :label="$t('notes.base.removeSort')" @click="putSort(i, null)" />
        </li>
      </ul>
      <button type="button" class="btn btn-quiet -ml-2 mt-1" @click="setSort([...sort, { property: 'file.name', desc: false }])"><Plus :size="13" aria-hidden="true" />{{ $t("notes.base.addSort") }}</button>
    </fieldset>
    <fieldset class="min-w-0">
      <legend class="mb-1 font-semibold">{{ $t("notes.base.group") }}</legend>
      <div class="flex gap-1">
        <UiSelect class="min-w-0 flex-1" :model-value="group?.property ?? ''" :options="[{ value: '', label: $t('notes.base.noGroupBy') }, ...(group ? withCurrent(group.property) : properties)]" :label="$t('notes.base.group')" @update:model-value="(p) => change((f, at) => f.setGroup(at, p ? { property: p, desc: group?.desc ?? false } : null))" />
        <UiSelect v-if="group" class="w-32! shrink-0" :model-value="group.desc ? 'desc' : 'asc'" :options="directions" :label="$t('notes.base.group')" @update:model-value="(d) => change((f, at) => f.setGroup(at, { property: group!.property, desc: d === 'desc' }))" />
      </div>
    </fieldset>
  </div>
</template>
