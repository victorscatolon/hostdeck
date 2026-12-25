<script setup lang="ts">
/** What did not work, item by item. */
import { TriangleAlert, X } from "@lucide/vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import type { ContainerFailure } from "@/stores/containers";
defineProps<{ failures: ContainerFailure[] }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
</script>
<template>
  <div role="alert" class="flex shrink-0 items-start gap-2 border-b border-line bg-danger-soft py-1.5 pl-4 pr-2">
    <TriangleAlert :size="14" class="mt-0.5 shrink-0 text-danger" aria-hidden="true" />
    <div class="min-w-0 flex-1">
      <p class="font-semibold">{{ t("containers.failed", { n: failures.length }, failures.length) }}</p>
      <ul class="selectable max-h-28 overflow-y-auto">
        <li v-for="f in failures" :key="f.id" class="[overflow-wrap:anywhere]">
          <span class="font-medium">{{ f.name }}</span>: {{ t(`errors.${f.error.code}.title`) }} <span v-if="f.error.message" class="font-mono text-xs text-muted">{{ f.error.message }}</span>
        </li>
      </ul>
    </div>
    <IconButton :icon="X" :size="14" :label="t('containers.dismissFailures')" @click="emit('close')" />
  </div>
</template>
