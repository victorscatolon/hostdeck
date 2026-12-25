<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { emptyParam } from "@/lib/api/defaults";
import { pathNames, syncPathVars } from "@/lib/api/url";
import KeyValueTable from "../fields/KeyValueTable.vue";

const request = defineModel<ApiRequest>({ required: true });
defineProps<{ variables: ApiVisibleVariable[] }>();
const { t } = useI18n();
const names = computed(() => pathNames(request.value.url));
const paths = computed({ get: () => syncPathVars(request.value.pathVars, names.value), set: (v) => (request.value.pathVars = v) });
</script>
<template>
  <div class="h-full overflow-y-auto pb-4">
    <KeyValueTable v-if="names.length" v-model="paths" fixed :label="t('api.pane.params.path')" :make="emptyParam" :variables="variables" class="mb-2" />
    <KeyValueTable v-model="request.query" :label="t('api.pane.params.query')" :make="emptyParam" :variables="variables" />
  </div>
</template>
