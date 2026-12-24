<script setup lang="ts">
import { CircleCheck, Info, TriangleAlert, X } from "@lucide/vue";
import { type ToastAction, useUi } from "@/stores/ui";
const ui = useUi();
function act(id: number, action: ToastAction) {
  ui.dismiss(id);
  action.run().catch(ui.fail);
}
</script>
<template>
  <Teleport to="body">
    <div class="pointer-events-none fixed bottom-9 right-3 z-[70] flex w-[360px] max-w-[calc(100vw-24px)] flex-col gap-2" aria-live="polite">
      <div
        v-for="x in ui.toasts"
        :key="x.id"
        :role="x.tone === 'error' ? 'alert' : 'status'"
        class="selectable pointer-events-auto flex items-start gap-2.5 rounded-lg border border-line bg-raised py-2.5 pl-3 pr-1.5 shadow-pop"
      >
        <TriangleAlert v-if="x.tone === 'error'" :size="16" class="mt-px shrink-0 text-danger" aria-hidden="true" />
        <CircleCheck v-else-if="x.tone === 'ok'" :size="16" class="mt-px shrink-0 text-accent" aria-hidden="true" />
        <Info v-else :size="16" class="mt-px shrink-0 text-muted" aria-hidden="true" />
        <div class="min-w-0 flex-1">
          <p class="font-semibold">{{ x.title }}</p>
          <p v-if="x.body" class="max-h-40 overflow-auto whitespace-pre-line text-muted">{{ x.body }}</p>
          <p v-if="x.error?.message" class="mt-1 max-h-24 overflow-auto font-mono text-2xs text-faint [overflow-wrap:anywhere]">{{ x.error.message }}</p>
          <button v-if="x.action" type="button" class="btn mt-2" @click="act(x.id, x.action)">{{ x.action.label }}</button>
        </div>
        <button type="button" class="icon-btn -mt-1" :aria-label="$t('common.dismiss')" @click="ui.dismiss(x.id)"><X :size="14" aria-hidden="true" /></button>
      </div>
    </div>
  </Teleport>
</template>
