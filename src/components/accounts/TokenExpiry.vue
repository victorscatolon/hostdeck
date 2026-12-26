<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { daysLeft, expiryState } from "@/lib/accounts/expiry";
import { formatDay } from "@/lib/format";

/** Day the token expires, `YYYY-MM-DD`. The slot is for the action, such as renewing. */
const props = defineProps<{ date: string | null }>();
const { t } = useI18n();
const state = computed(() => expiryState(props.date));
const text = computed(() => {
  if (!props.date || state.value === "none") return "";
  if (state.value === "expired") return t("accounts.expired", { date: formatDay(props.date) });
  if (state.value === "ok") return t("accounts.validUntil", { date: formatDay(props.date) });
  const days = daysLeft(props.date);
  return t("accounts.expiresIn", { n: days }, days);
});
</script>
<template>
  <span v-if="text" class="inline-flex items-center gap-2" :class="state === 'ok' ? 'text-muted' : 'text-danger'">{{ text }}<slot v-if="state !== 'ok'" /></span>
</template>
