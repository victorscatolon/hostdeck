import type { InjectionKey, Ref } from "vue";

/** Given to the dialogs that are a step of another one: they show how to go back and do not fade in again. */
export interface DialogStep {
  back: Ref<(() => void) | null>;
  moved: Ref<boolean>;
}
export const DIALOG_STEP: InjectionKey<DialogStep> = Symbol("dialog-step");
