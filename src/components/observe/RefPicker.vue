<script setup lang="ts">
import { computed } from "vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { Signal } from "@/ipc/bindings/Signal";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import { optionKey, refOptions } from "@/lib/observe/dashboards";

/** Saved sources, SSH hosts and databases. `none` adds a choice without any. */
defineOptions({ inheritAttrs: false });
const model = defineModel<SourceRef | null>({ required: true });
const props = defineProps<{ id?: string; label?: string; placeholder?: string; signals?: Signal[]; only?: SourceRef["type"]; none?: string; keep?: (ref: SourceRef) => boolean }>();
const options = computed(() => refOptions(props.signals).filter((o) => (!props.only || o.ref.type === props.only) && (props.keep?.(o.ref) ?? true)));
const shown = computed(() => [...(props.none ? [{ value: "", label: props.none }] : []), ...options.value]);
</script>
<template>
  <UiSelect :id="id" :model-value="optionKey(model)" :options="shown" :label="label" :placeholder="placeholder" v-bind="$attrs" @update:model-value="model = options.find((o) => o.value === $event)?.ref ?? null" />
</template>
