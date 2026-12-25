<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiDialog from "@/components/ui/UiDialog.vue";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import { originText, valueText } from "@/lib/api/variable-text";
import { matchVariables } from "@/lib/api/variables";

const props = defineProps<{ variables: ApiVisibleVariable[] }>();
const emit = defineEmits<{ close: []; edit: [] }>();
const { t } = useI18n();
const filter = ref("");
const rows = computed(() => matchVariables(props.variables, filter.value.trim(), 500));
</script>
<template>
  <UiDialog :title="t('api.pane.variable.title')" :description="t('api.pane.variable.body')" :width="640" @close="emit('close')">
    <input v-model="filter" type="text" class="field mb-2" :placeholder="t('api.pane.tree.filter')" :aria-label="t('api.pane.tree.filter')" spellcheck="false" />
    <div class="h-[46vh] overflow-y-auto border-y border-line">
      <table class="w-full table-fixed text-left text-xs">
        <thead class="sticky top-0 bg-bg text-muted"><tr><th class="w-[32%] px-2 py-1.5 font-semibold">{{ t("api.pane.table.key") }}</th><th class="px-2 font-semibold">{{ t("api.pane.table.value") }}</th><th class="w-[34%] px-2 font-semibold">{{ t("api.pane.variable.origin") }}</th></tr></thead>
        <tbody>
          <tr v-for="v in rows" :key="v.key" class="border-t border-line"><td class="selectable truncate px-2 py-1 font-mono" :title="v.key">{{ v.key }}</td><td class="selectable truncate px-2 font-mono" :class="(v.secret || v.dynamic || !v.value) && 'text-muted'" :title="v.secret ? '' : v.value">{{ valueText(v) }}</td><td class="truncate px-2 text-muted" :title="originText(v)">{{ originText(v) }}</td></tr>
        </tbody>
      </table>
      <p v-if="!rows.length" class="px-2 py-4 text-muted">{{ t("sidebar.nothing") }}</p>
    </div>
    <template #footer><button type="button" class="btn" @click="emit('edit')">{{ t("api.pane.environment.manage") }}</button><button type="button" class="btn btn-primary" @click="emit('close')">{{ t("common.close") }}</button></template>
  </UiDialog>
</template>
