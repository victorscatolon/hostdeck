<script setup lang="ts">
import { TriangleAlert } from "@lucide/vue";
import type { AppError } from "@/ipc/bindings/AppError";
/** What happened and what to do, from the stable code or from who knows more about it; the diagnostic stays collapsed. */
defineProps<{ error: AppError; title?: string; action?: string; inline?: boolean; onRetry?: () => void }>();
</script>
<template>
  <div role="alert" class="selectable" :class="inline ? 'rounded-md bg-danger-soft px-3 py-2.5' : 'mx-auto max-w-[460px] px-6 py-10'">
    <div class="flex items-start gap-2.5">
      <TriangleAlert :size="16" class="mt-px shrink-0 text-danger" aria-hidden="true" />
      <div class="min-w-0 flex-1">
        <p class="font-semibold">{{ title ?? $t(`errors.${error.code}.title`) }}</p>
        <p class="mt-0.5 text-muted">{{ action ?? $t(`errors.${error.code}.action`) }}</p>
        <p v-if="error.message" class="mt-1.5 max-h-40 overflow-auto whitespace-pre-wrap font-mono text-xs text-muted [overflow-wrap:anywhere]">{{ error.message }}<template v-if="error.detail">{{ "\n" + error.detail }}</template></p>
        <div v-if="$slots.default || onRetry" class="mt-3 flex flex-wrap gap-2">
          <button v-if="onRetry" type="button" class="btn" @click="onRetry">{{ $t("common.retry") }}</button>
          <slot />
        </div>
      </div>
    </div>
  </div>
</template>
