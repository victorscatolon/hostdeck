<script setup lang="ts">
import { ArrowLeft, X } from "@lucide/vue";
import { DialogClose, DialogContent, DialogDescription, DialogOverlay, DialogPortal, DialogRoot, DialogTitle } from "reka-ui";
import { inject } from "vue";
import { useI18n } from "vue-i18n";
import { isAndroid } from "@/lib/platform";
import { DIALOG_STEP } from "@/lib/dialog-step";

const props = defineProps<{
  title: string;
  description?: string;
  width?: number;
  /** Prevents closing by Esc or by clicking outside: the answer is mandatory. */
  strict?: boolean;
  tone?: "danger" | "prod";
}>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const step = inject(DIALOG_STEP, null);
/** Moving between steps changes the dialog in place. */
const entrance = step?.moved.value ? "" : "appear";
const guard = (e: Event) => {
  if (props.strict) e.preventDefault();
};
/** Clicking outside does not discard a filled form: only Esc and the buttons close it. */
const outside = (e: Event) => e.preventDefault();
/** The focus goes to the first field or to the safe action in the footer, never to the "x". */
function focusFirst(e: Event) {
  const root = e.target as HTMLElement;
  // On a phone it would open the keyboard over the dialog.
  if (isAndroid && !root.querySelector("[autofocus]")) return;
  const target =
    root.querySelector<HTMLElement>("[autofocus]") ??
    root.querySelector<HTMLElement>("[data-body] :is(input, textarea, [role=combobox]):not([disabled])") ??
    root.querySelector<HTMLElement>("footer .btn:not([disabled])");
  if (!target) return;
  e.preventDefault();
  target.focus();
}
</script>
<template>
  <DialogRoot :open="true" @update:open="(o) => !o && emit('close')">
    <DialogPortal>
      <DialogOverlay class="scrim" :class="entrance" />
      <DialogContent
        class="fixed left-1/2 top-1/2 z-50 flex max-h-[88vh] max-md:max-h-[96%] w-[94vw] max-md:w-[calc(100%-16px)] -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-lg border border-line bg-bg shadow-pop"
        :class="entrance"
        :style="{ maxWidth: `${width ?? 520}px` }"
        @open-auto-focus="focusFirst"
        @escape-key-down="guard"
        @pointer-down-outside="outside"
        @interact-outside="outside"
      >
        <div v-if="tone === 'prod'" class="prod-strip" />
        <header class="flex items-start gap-3 px-5 pb-3 pt-4">
          <button v-if="step?.back.value && !strict" type="button" class="icon-btn -ml-2 -mt-1" :aria-label="t('common.back')" :title="t('common.back')" @click="step.back.value()"><ArrowLeft :size="15" aria-hidden="true" /></button>
          <div class="min-w-0 flex-1">
            <DialogTitle class="text-base font-semibold" :class="tone === 'danger' && 'text-danger'">{{ title }}</DialogTitle>
            <DialogDescription class="text-muted" :class="description ? 'mt-1' : 'sr-only'">{{ description || title }}</DialogDescription>
          </div>
          <DialogClose v-if="!strict" class="icon-btn -mr-2 -mt-1" :aria-label="t('common.close')" :title="t('common.close')">
            <X :size="15" aria-hidden="true" />
          </DialogClose>
        </header>
        <div data-body class="min-h-0 flex-1 overflow-y-auto px-5 pb-4 pt-0.5"><slot /></div>
        <footer v-if="$slots.footer" class="flex items-center justify-end gap-2 border-t border-line bg-panel px-5 py-3 max-md:flex-wrap max-md:px-4">
          <slot name="footer" />
        </footer>
      </DialogContent>
    </DialogPortal>
  </DialogRoot>
</template>
