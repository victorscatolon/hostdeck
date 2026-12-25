<script setup lang="ts">
import { TriangleAlert } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import UiError from "@/components/ui/UiError.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import { knownDetail } from "@/lib/api/errors";
/** `UiError`, with the texts and the way out of the errors that only requests have. */
const props = defineProps<{ error: AppError; onRetry?: () => void; onChoose?: () => void }>();
const { t } = useI18n();
const known = computed(() => knownDetail(props.error));
</script>
<template>
  <UiError v-if="!known" :error="error" inline :on-retry="onRetry" />
  <div v-else role="alert" class="selectable flex items-start gap-2.5 rounded-md bg-danger-soft px-3 py-2.5">
    <TriangleAlert :size="16" class="mt-px shrink-0 text-danger" aria-hidden="true" />
    <div class="min-w-0 flex-1">
      <p class="font-semibold">{{ t(`api.errors.${known}.title`) }}</p>
      <p class="mt-0.5 text-muted">{{ t(`api.errors.${known}.action`) }}</p>
      <div v-if="onRetry || onChoose" class="mt-3 flex flex-wrap gap-2">
        <button v-if="known === 'fileNotChosen' && onChoose" type="button" class="btn" @click="onChoose">{{ t("api.pane.body.chooseFile") }}</button>
        <button v-if="onRetry" type="button" class="btn" @click="onRetry">{{ t("common.retry") }}</button>
      </div>
    </div>
  </div>
</template>
