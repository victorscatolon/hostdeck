<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { McpAccess } from "@/ipc/bindings/McpAccess";
import type { McpArea } from "@/ipc/bindings/McpArea";
import { writable } from "@/lib/agents/areas";
/** Nothing, reading or writing. `null` in the model is nothing; `undefined`, items that differ. */
const props = defineProps<{ modelValue: McpAccess | null | undefined; area: McpArea; label: string; readOnly?: boolean }>();
const emit = defineEmits<{ "update:modelValue": [value: McpAccess | null] }>();
const { t } = useI18n();
const options = computed(() => {
  const all: { value: McpAccess | null; label: string; disabled?: boolean }[] = [{ value: null, label: t("agents.access.none") }, { value: "read", label: t("agents.access.read") }];
  if (writable(props.area)) all.push({ value: "write", label: t(props.area === "apis" ? "agents.sendShort" : "agents.access.write"), disabled: props.readOnly });
  return all;
});
function onKey(e: KeyboardEvent) {
  const by = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
  if (!by) return;
  e.preventDefault();
  const open = options.value.filter((o) => !o.disabled);
  const at = open.findIndex((o) => o.value === props.modelValue);
  const next = open[(Math.max(at, 0) + by + open.length) % open.length];
  emit("update:modelValue", next.value);
  const index = options.value.indexOf(next);
  (e.currentTarget as HTMLElement).querySelectorAll<HTMLElement>("[role=radio]")[index]?.focus();
}
</script>
<template>
  <div role="radiogroup" :aria-label="label" class="flex shrink-0 overflow-hidden rounded-md border border-edge bg-raised" @keydown="onKey">
    <button
      v-for="(o, i) in options" :key="o.label" type="button" role="radio" :aria-checked="o.value === modelValue" :disabled="o.disabled"
      :tabindex="o.value === modelValue || (modelValue === undefined && i === 0) ? 0 : -1"
      class="h-6 border-l border-line px-2 text-xs text-muted first:border-l-0 hover:bg-hover focus-visible:-outline-offset-2 disabled:opacity-45 aria-checked:font-semibold aria-checked:text-text"
      :class="o.value === modelValue && (o.value ? 'bg-accent-soft' : 'bg-hover')"
      @click="emit('update:modelValue', o.value)"
    >{{ o.label }}</button>
  </div>
</template>
