<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { emptyParam } from "@/lib/api/defaults";
import { automaticHeaders, HEADER_NAMES, headerValues } from "@/lib/api/headers";
import KeyValueTable from "../fields/KeyValueTable.vue";

const request = defineModel<ApiRequest>({ required: true });
const props = defineProps<{ variables: ApiVisibleVariable[]; hasAuth: boolean }>();
const { t } = useI18n();
const automatic = computed(() => (request.value.kind === "grpc" ? [] : automaticHeaders(request.value, props.hasAuth)));
</script>
<template>
  <div class="h-full overflow-y-auto pb-4">
    <KeyValueTable v-model="request.headers" :label="t(request.kind === 'grpc' ? 'api.pane.grpc.metadata' : 'api.pane.headers.title')" :make="emptyParam" :variables="variables" :names="request.kind === 'grpc' ? undefined : HEADER_NAMES" :values-of="headerValues" />
    <template v-if="automatic.length">
      <h3 class="mt-3 px-3 text-xs font-semibold text-muted">{{ t("api.pane.headers.automatic") }}</h3>
      <p class="px-3 text-xs text-faint">{{ t("api.pane.headers.automaticHint") }}</p>
      <dl class="mt-1.5 grid grid-cols-[minmax(110px,auto)_1fr] gap-x-4 gap-y-1 px-3 font-mono text-xs text-faint">
        <template v-for="h in automatic" :key="h.key"><dt :class="h.replaced && 'line-through'">{{ h.key }}</dt><dd class="truncate" :class="h.value === null || h.replaced ? 'font-sans' : ''">{{ h.replaced ? t("api.pane.headers.replaced") : (h.value ?? t("api.pane.headers.onSend")) }}</dd></template>
      </dl>
    </template>
  </div>
</template>
