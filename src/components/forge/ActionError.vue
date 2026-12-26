<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import UiError from "@/components/ui/UiError.vue";
import type { AppError } from "@/ipc/bindings/AppError";

/** An action that was not done, or that may have been: by then everything was read again, unless it was `creating`. */
const props = defineProps<{ error: AppError; creating?: boolean }>();
const { t } = useI18n();
const REASONS = { conflict: "changed", network: "unsure", timeout: "unsure", permissionDenied: "denied", invalidInput: "rejected" } as const;
const CREATING = { ...REASONS, conflict: "rejected", network: "unsureNew", timeout: "unsureNew" } as const;
const reason = computed(() => (props.error.code in REASONS ? (props.creating ? CREATING : REASONS)[props.error.code as keyof typeof REASONS] : null));
</script>
<template>
  <UiError :error="error" :title="reason ? t(`forge.failed.${reason}.title`) : undefined" :action="reason ? t(`forge.failed.${reason}.action`) : undefined" inline />
</template>
