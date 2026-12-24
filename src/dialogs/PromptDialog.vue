<script setup lang="ts">
import { nextTick, onMounted, ref } from "vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiField from "@/components/ui/UiField.vue";
import type { DialogMap } from "@/stores/ui";
const props = defineProps<DialogMap["prompt"]>();
const emit = defineEmits<{ close: [] }>();
const text = ref(props.value ?? "");
const input = ref<HTMLInputElement | null>(null);
onMounted(async () => {
  await nextTick();
  const dot = text.value.lastIndexOf(".");
  input.value?.focus();
  input.value?.setSelectionRange(0, props.selectStem && dot > 0 ? dot : text.value.length);
});
function answer(value: string | null) {
  props.resolve(value);
  emit("close");
}
const valid = () => (props.password ? text.value !== "" : text.value.trim() !== "");
const submit = () => valid() && answer(props.password ? text.value : text.value.trim());
</script>
<template>
  <UiDialog :title="title" :width="420" @close="answer(null)">
    <form id="prompt-form" @submit.prevent="submit">
      <UiField v-slot="{ id, describedby }" :label="label" :hint="hint">
        <input :id="id" ref="input" v-model="text" :type="password ? 'password' : 'text'" class="field" autocomplete="off" spellcheck="false" :aria-describedby="describedby" />
      </UiField>
    </form>
    <template #footer>
      <button type="button" class="btn" @click="answer(null)">{{ $t("common.cancel") }}</button>
      <button type="submit" form="prompt-form" class="btn btn-primary" :disabled="!valid()">{{ confirmLabel ?? $t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
