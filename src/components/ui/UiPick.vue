<script setup lang="ts">
import { List } from "@lucide/vue";
import { computed, nextTick, ref } from "vue";
import IconButton from "./IconButton.vue";
import type { SelectOption } from "./types";
import UiSelect from "./UiSelect.vue";

/** A list of the usual values that also takes one typed by hand. */
const model = defineModel<string>({ required: true });
const props = defineProps<{ options: SelectOption[]; id?: string; invalid?: boolean; describedby?: string }>();
const OTHER = "\u0001";
const typing = ref(false);
const input = ref<HTMLInputElement | null>(null);
const all = computed(() => [
  ...props.options,
  // A value that is not in the list keeps showing.
  ...(props.options.some((o) => o.value === model.value) ? [] : [{ value: model.value, label: model.value }]),
  { value: OTHER, label: "" },
]);
async function choose(value: string) {
  if (value !== OTHER) return void (model.value = value);
  typing.value = true;
  await nextTick();
  // The list gives the focus back to its button when it closes.
  setTimeout(() => (input.value?.focus(), input.value?.select()), 0);
}
</script>
<template>
  <div v-if="typing" class="flex gap-1">
    <input :id="id" ref="input" v-model="model" type="text" class="field font-mono" spellcheck="false" autocomplete="off" :aria-invalid="invalid" :aria-describedby="describedby" />
    <IconButton :icon="List" :size="14" :label="$t('remote.pick.list')" @click="typing = false" />
  </div>
  <UiSelect v-else :id="id" :model-value="model" :options="all.map((o) => (o.value === OTHER ? { ...o, label: $t('remote.pick.other') } : o))" :aria-invalid="invalid" :aria-describedby="describedby" @update:model-value="choose" />
</template>
