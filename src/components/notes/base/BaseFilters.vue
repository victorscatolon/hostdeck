<script setup lang="ts">
import { Plus, X } from "@lucide/vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { SelectOption } from "@/components/ui/types";
import { isFileTest, needsValue, OPERATORS, type Condition, type Filters, type Operator, type Rule } from "@/lib/notes/base/edit";

const props = defineProps<{ title: string; filters: Filters; properties: SelectOption[]; /** Declared or guessed type of a property. */ kindOf: (id: string) => string | undefined }>();
const emit = defineEmits<{ change: [mode: "and" | "or", conditions: Condition[]] }>();
const { t } = useI18n();
const operators = OPERATORS.map((value) => ({ value, label: t(`notes.base.operators.${value}`) }));
const modes = (["and", "or"] as const).map((value) => ({ value, label: t(`notes.base.${value}`) }));
const send = (conditions: Condition[], mode = props.filters.mode ?? "and") => emit("change", mode, conditions);
const put = (i: number, c: Condition | null) => send(props.filters.conditions.flatMap((old, k) => (k !== i ? [old] : c ? [c] : [])));
const quoted = (property: string, value: string) => props.kindOf(property) === "text" || !/^(-?\d+(\.\d+)?|true|false)$/.test(value);
const setValue = (i: number, rule: Rule, value: string) => value !== rule.value && put(i, { ...rule, value, quoted: quoted(rule.property, value) });
const setOperator = (i: number, rule: Rule, op: Operator) => put(i, { ...rule, op });
const setProperty = (i: number, rule: Rule, property: string) => put(i, { ...rule, property, quoted: quoted(property, rule.value) });
const add = () => send([...props.filters.conditions, { kind: "rule", property: "file.name", op: "contains", value: "", quoted: true }]);
/** Properties that the file uses and no note has still need an option. */
const options = (rule: Rule) => (props.properties.some((p) => p.value === rule.property) ? props.properties : [{ value: rule.property, label: rule.property }, ...props.properties]);
</script>
<template>
  <fieldset class="min-w-0">
    <legend class="mb-1.5 font-semibold">{{ title }}</legend>
    <p v-if="filters.mode === null" class="text-muted">{{ $t("notes.base.complex") }}</p>
    <template v-else>
      <UiSelect v-if="filters.conditions.length > 1" class="mb-2" :model-value="filters.mode" :options="modes" :label="$t('notes.base.match')" @update:model-value="send(filters.conditions, $event as 'and' | 'or')" />
      <ul class="space-y-2">
        <li v-for="(c, i) in filters.conditions" :key="i" class="flex items-start gap-1">
          <p v-if="c.kind === 'nested'" class="min-w-0 flex-1 text-muted" :title="c.text">{{ $t("notes.base.nested") }}</p>
          <input v-else-if="c.kind === 'expression'" type="text" class="field min-w-0 flex-1 font-mono text-xs" spellcheck="false" :value="c.text" :aria-label="$t('notes.base.expression')" @change="put(i, { kind: 'expression', text: ($event.target as HTMLInputElement).value })" />
          <div v-else class="grid min-w-0 flex-1 grid-cols-2 gap-1">
            <UiSelect v-if="!isFileTest(c.op)" :model-value="c.property" :options="options(c)" :label="$t('notes.base.property')" @update:model-value="setProperty(i, c, $event)" />
            <UiSelect :class="isFileTest(c.op) && 'col-span-2'" :model-value="c.op" :options="operators" :label="$t('notes.base.operator')" @update:model-value="setOperator(i, c, $event as Operator)" />
            <input v-if="needsValue(c.op)" type="text" class="field col-span-2" :value="c.value" :aria-label="$t('notes.base.value')" :placeholder="$t('notes.base.value')" @change="setValue(i, c, ($event.target as HTMLInputElement).value)" />
          </div>
          <IconButton :icon="X" :size="13" :label="$t('notes.base.removeFilter')" @click="put(i, null)" />
        </li>
      </ul>
      <button type="button" class="btn btn-quiet -ml-2 mt-1" @click="add"><Plus :size="13" aria-hidden="true" />{{ $t("notes.base.addFilter") }}</button>
    </template>
  </fieldset>
</template>
