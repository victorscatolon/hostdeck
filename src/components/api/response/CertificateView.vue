<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import type { ApiCertificate } from "@/ipc/bindings/ApiCertificate";
import { formatDate } from "@/lib/format";
const props = defineProps<{ certificate: ApiCertificate; title?: string }>();
const { t } = useI18n();
const now = ref(Date.now());
const state = computed(() => (now.value > props.certificate.notAfter ? "expired" : now.value < props.certificate.notBefore ? "future" : null));
const rows = computed(() => [
  { key: "subject", value: props.certificate.subject },
  { key: "issuer", value: props.certificate.issuer },
  { key: "names", value: props.certificate.names.join(", ") },
  { key: "valid", value: `${formatDate(props.certificate.notBefore)} – ${formatDate(props.certificate.notAfter)}` },
  { key: "fingerprint", value: props.certificate.fingerprint },
].filter((r) => r.value));
</script>
<template>
  <section>
    <h3 v-if="title" class="mb-1 text-xs font-semibold">{{ title }}</h3>
    <dl class="grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1 text-xs">
      <template v-for="r in rows" :key="r.key"><dt class="text-muted">{{ t(`api.pane.certificate.${r.key}`) }}</dt><dd class="selectable font-mono [overflow-wrap:anywhere]">{{ r.value }}<span v-if="r.key === 'valid' && state" class="ml-2 font-sans font-semibold text-danger">{{ t(`api.pane.certificate.${state}`) }}</span></dd></template>
    </dl>
  </section>
</template>
