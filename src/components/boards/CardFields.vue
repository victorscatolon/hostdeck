<script setup lang="ts">
import { useI18n } from "vue-i18n";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { CardField } from "@/ipc/bindings/CardField";
import type { CardFieldValue } from "@/ipc/bindings/CardFieldValue";
import type { NamedItem } from "@/ipc/bindings/NamedItem";
import { boardPeople } from "@/ipc/commands";
import { hasValue } from "@/lib/boards/fields";
import PickList from "./PickList.vue";

/** Fields the tool asks for when creating or moving. */
const values = defineModel<Record<string, CardFieldValue>>({ required: true });
const props = defineProps<{ fields: CardField[]; accountId: string; boardId: string; touched: boolean }>();
const { t } = useI18n();
const people = new Map<string, NamedItem>();

function set(field: CardField, value: CardFieldValue | null) {
  const next = Object.fromEntries(Object.entries(values.value).filter(([id]) => id !== field.id));
  values.value = value && hasValue(value) ? { ...next, [field.id]: value } : next;
}
const text = (field: CardField) => {
  const v = values.value[field.id];
  return v && "value" in v ? String(v.value) : "";
};
function type(field: CardField, typed: string) {
  if (field.kind !== "number") return set(field, { type: field.kind === "date" ? "date" : "text", value: typed });
  const value = Number.parseFloat(typed.replace(",", "."));
  set(field, Number.isFinite(value) ? { type: "number", value } : null);
}
const option = (field: CardField) => {
  const v = values.value[field.id];
  return v?.type === "option" ? v.id : "";
};
const optionsOf = (field: CardField) => {
  const v = values.value[field.id];
  return v?.type === "options" ? field.options.filter((o) => v.ids.includes(o.id)) : [];
};
const userOf = (field: CardField) => {
  const v = values.value[field.id];
  return v?.type === "user" ? [people.get(v.id) ?? { id: v.id, name: v.id }] : [];
};
function setUser(field: CardField, [user]: NamedItem[]) {
  if (user) people.set(user.id, user);
  set(field, user ? { type: "user", id: user.id } : null);
}
const loadPeople = (search: string, opId: string) => boardPeople(props.accountId, props.boardId, search, opId);
const loadOptions = (field: CardField) => (search: string) => Promise.resolve(field.options.filter((o) => o.name.toLowerCase().includes(search.toLowerCase())));
const errorOf = (field: CardField) => (props.touched && field.required && !values.value[field.id] ? t("form.required") : null);
</script>
<template>
  <template v-for="f in fields" :key="f.id">
    <p v-if="f.kind === 'unsupported'" class="rounded-md bg-panel px-3 py-2 text-muted">{{ t("boards.field.unsupported", { name: f.name }) }}</p>
    <UiField v-else v-slot="{ id, invalid, describedby }" :label="f.name" :optional="!f.required" :error="errorOf(f)">
      <UiSelect v-if="f.kind === 'option'" :id="id" :model-value="option(f)" :options="f.options.map((o) => ({ value: o.id, label: o.name }))" :placeholder="t('boards.field.choose')" :aria-invalid="invalid" :aria-describedby="describedby" @update:model-value="set(f, { type: 'option', id: $event })" />
      <PickList v-else-if="f.kind === 'options'" :id="id" many :label="f.name" :model-value="optionsOf(f)" :load="loadOptions(f)" :invalid="invalid" @update:model-value="set(f, { type: 'options', ids: $event.map((o) => o.id) })" />
      <PickList v-else-if="f.kind === 'user'" :id="id" :label="f.name" :model-value="userOf(f)" :load="loadPeople" :invalid="invalid" @update:model-value="setUser(f, $event)" />
      <textarea v-else-if="f.kind === 'longText'" :id="id" class="field" rows="3" :value="text(f)" :aria-invalid="invalid" :aria-describedby="describedby" @input="type(f, ($event.target as HTMLTextAreaElement).value)" />
      <input v-else :id="id" class="field" :type="f.kind === 'date' ? 'date' : 'text'" :inputmode="f.kind === 'number' ? 'decimal' : undefined" :value="f.kind === 'number' ? undefined : text(f)" autocomplete="off" :aria-invalid="invalid" :aria-describedby="describedby" @input="type(f, ($event.target as HTMLInputElement).value)" />
    </UiField>
  </template>
</template>
