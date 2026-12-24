<script setup lang="ts">
import { computed } from "vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiProgress from "@/components/ui/UiProgress.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import { useUpdates } from "@/stores/updates";
const emit = defineEmits<{ close: [] }>();
const updates = useUpdates();
const action = computed(() => {
  if (updates.state === "restart") return { label: "update.restart", run: updates.restart };
  if (updates.state === "ready") return { label: "update.install", run: updates.install };
  return { label: "update.download", run: updates.download };
});
</script>
<template>
  <UiDialog :title="$t('update.title', { version: updates.version })" :description="$t(`update.hint.${updates.state}`)" :width="520" @close="emit('close')">
    <p v-if="updates.update?.body" class="selectable max-h-72 overflow-y-auto whitespace-pre-line rounded-md border border-line px-3 py-2.5">{{ updates.update.body }}</p>
    <UiProgress v-if="updates.progress" class="mt-3" :done="updates.progress.done" :total="updates.progress.total || null" :label="$t('update.download')" />
    <UiError v-if="updates.error" class="mt-3" :error="updates.error" inline />
    <template #footer>
      <button type="button" class="btn" @click="emit('close')">{{ $t("update.later") }}</button>
      <button v-if="updates.pending" type="button" class="btn btn-primary" :disabled="updates.busy" @click="action.run"><UiSpinner v-if="updates.busy" :size="12" />{{ $t(action.label) }}</button>
    </template>
  </UiDialog>
</template>
