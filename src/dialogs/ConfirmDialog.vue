<script setup lang="ts">
import { computed, ref } from "vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiField from "@/components/ui/UiField.vue";
import type { DialogMap } from "@/stores/ui";
const props = defineProps<DialogMap["confirm"]>();
const emit = defineEmits<{ close: [] }>();
const text = ref("");
const ready = computed(() => !props.typed || text.value === props.typed);
function answer(ok: boolean) {
  if (ok && !ready.value) return;
  props.resolve(ok);
  emit("close");
}
</script>
<template>
  <UiDialog :title="title" :description="body" :width="440" @close="answer(false)">
    <ul v-if="items?.length" class="mb-3 max-h-48 overflow-y-auto rounded-md border border-line">
      <li v-for="(i, n) in items" :key="n" class="truncate border-b border-line px-2.5 py-1 last:border-0">{{ i }}</li>
    </ul>
    <form v-if="typed" @submit.prevent="answer(true)">
      <UiField v-slot="{ id }" :label="$t('confirm.typeToConfirm', { text: typed })">
        <input :id="id" v-model="text" type="text" class="field font-mono" autocomplete="off" spellcheck="false" />
      </UiField>
    </form>
    <template #footer>
      <button type="button" class="btn" @click="answer(false)">{{ $t("common.cancel") }}</button>
      <button type="button" class="btn" :class="danger ? 'btn-danger' : 'btn-primary'" :disabled="!ready" @click="answer(true)">{{ confirmLabel ?? $t("common.confirm") }}</button>
    </template>
  </UiDialog>
</template>
