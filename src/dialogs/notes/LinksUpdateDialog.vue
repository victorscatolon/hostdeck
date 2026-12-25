<script setup lang="ts">
import UiDialog from "@/components/ui/UiDialog.vue";
import type { DialogMap } from "@/stores/ui";

const props = defineProps<DialogMap["noteLinksUpdate"]>();
const emit = defineEmits<{ close: [] }>();
function answer(update: boolean | null) {
  props.resolve(update);
  emit("close");
}
</script>
<template>
  <UiDialog :title="$t('notes.shell.links.title')" :width="440" @close="answer(null)">
    <p>{{ $t("notes.shell.links.body", { n: count }, count) }}</p>
    <template #footer>
      <button type="button" class="btn" @click="answer(null)">{{ $t("common.cancel") }}</button>
      <button type="button" class="btn" @click="answer(false)">{{ $t("notes.shell.links.keep") }}</button>
      <button type="button" class="btn btn-primary" autofocus @click="answer(true)">{{ $t("notes.shell.links.update") }}</button>
    </template>
  </UiDialog>
</template>
