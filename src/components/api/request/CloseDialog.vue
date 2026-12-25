<script setup lang="ts">
import { useI18n } from "vue-i18n";
import UiDialog from "@/components/ui/UiDialog.vue";
defineProps<{ name: string }>();
const emit = defineEmits<{ answer: [choice: "save" | "discard" | null] }>();
const { t } = useI18n();
</script>
<template>
  <UiDialog :title="t('api.pane.close.title', { name })" :description="t('api.pane.close.body')" :width="440" @close="emit('answer', null)">
    <template #footer>
      <button type="button" class="btn mr-auto" @click="emit('answer', 'discard')">{{ t("api.pane.save.discard") }}</button>
      <button type="button" class="btn" @click="emit('answer', null)">{{ t("common.cancel") }}</button>
      <button type="button" class="btn btn-primary" autofocus @click="emit('answer', 'save')">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
