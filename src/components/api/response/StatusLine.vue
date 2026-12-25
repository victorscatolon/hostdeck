<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { ApiResponse } from "@/ipc/bindings/ApiResponse";
import { statusKey, statusTone } from "@/lib/api/response";
import { formatBytes, formatDuration } from "@/lib/format";
const props = defineProps<{ response: ApiResponse; live?: boolean }>();
const { t } = useI18n();
const tone = computed(() => statusTone(props.response.status));
const meaning = computed(() => t(`api.pane.status.${statusKey(props.response.status)}`));
</script>
<template>
  <span role="status" class="flex min-w-0 items-center gap-2 text-xs tabular-nums">
    <span class="shrink-0 font-semibold" :class="tone === 'error' ? 'text-danger' : tone === 'ok' ? 'text-accent' : 'text-text'" :title="meaning">{{ response.status }} {{ response.statusText }}<span class="sr-only">. {{ meaning }}</span></span>
    <span class="min-w-0 truncate text-muted"><template v-if="!live && response.timings.total"><span :title="t('api.pane.response.timeHint')">{{ formatDuration(response.timings.total) }}</span> · </template><span v-if="!live" :title="t('api.pane.response.sizeHint', { wire: formatBytes(response.transferred) })">{{ formatBytes(response.size) }}</span><template v-if="response.protocol">{{ live ? "" : " · " }}{{ response.protocol }}</template></span>
  </span>
</template>
