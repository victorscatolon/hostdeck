<script setup lang="ts">
import { TriangleAlert } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ApiFailure } from "@/ipc/bindings/ApiFailure";
import { knownDetail } from "@/lib/api/errors";
import CertificateView from "./CertificateView.vue";
/** Says at which step it stopped and what to do about it. */
const props = defineProps<{ failure: ApiFailure; trusting?: boolean; host?: string; /** Shows the button to choose again a file that this computer did not choose. */ onChoose?: () => void }>();
const emit = defineEmits<{ retry: []; trust: [] }>();
const known = computed(() => knownDetail(props.failure.error));
const texts = computed(() => (known.value ? `api.errors.${known.value}` : `api.pane.failure.${key.value}`));
const { t } = useI18n();
const refused = computed(() => props.failure.phase === "tls" && !!props.failure.certificate && !!props.failure.address);
const key = computed(() => (refused.value ? "certificate" : props.failure.error?.code === "timeout" ? "timeout" : props.failure.phase));
</script>
<template>
  <div role="alert" class="selectable max-w-[640px] px-5 py-6">
    <div class="flex items-start gap-2.5">
      <TriangleAlert :size="16" class="mt-px shrink-0 text-danger" aria-hidden="true" />
      <div class="min-w-0 flex-1">
        <p class="font-semibold">{{ t(`${texts}.title`, { host: host ?? "" }) }}</p>
        <p class="mt-0.5 max-w-[62ch] text-muted">{{ t(`${texts}.action`, { host: host ?? "" }) }}</p>
        <p v-if="failure.error?.message && !known" class="mt-2 max-h-40 overflow-auto whitespace-pre-wrap font-mono text-xs text-muted [overflow-wrap:anywhere]">{{ failure.error.message }}<template v-if="failure.error.detail">{{ "\n" + failure.error.detail }}</template></p>
        <div v-if="refused" class="mt-3 border-t border-line pt-3"><CertificateView :certificate="failure.certificate!" /></div>
        <div class="mt-3 flex flex-wrap gap-2">
          <button v-if="known === 'fileNotChosen' && onChoose" type="button" class="btn" @click="onChoose">{{ t("api.pane.body.chooseFile") }}</button>
          <button type="button" class="btn" @click="emit('retry')">{{ t("common.retry") }}</button>
          <button v-if="refused" type="button" class="btn" :disabled="trusting" @click="emit('trust')"><UiSpinner v-if="trusting" />{{ t("api.pane.certificate.trust") }}</button>
        </div>
      </div>
    </div>
  </div>
</template>
