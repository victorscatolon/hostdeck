<script setup lang="ts">
import { useI18n } from "vue-i18n";
import TokenExpiry from "./TokenExpiry.vue";

/** `missing`: what the token does not allow, each one already translated. */
defineProps<{ user: string; expires: string | null; missing: string[] }>();
const { t } = useI18n();
</script>
<template>
  <div role="status" class="rounded-md bg-accent-soft px-3 py-2">
    <p>{{ t("accounts.connectedAs", { user }) }} <TokenExpiry :date="expires" /></p>
    <template v-if="missing.length">
      <p class="mt-1.5 font-medium">{{ t("accounts.notAllowed") }}</p>
      <ul class="list-disc pl-5"><li v-for="m in missing" :key="m">{{ m }}</li></ul>
    </template>
  </div>
</template>
