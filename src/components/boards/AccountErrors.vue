<script setup lang="ts">
import { TriangleAlert } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { useBoardNews } from "@/stores/board-news";
import { useEntities } from "@/stores/entities";

/** Accounts that are not answering. What they had already said stays on the screen. */
const { t } = useI18n();
const store = useBoardNews();
const entities = useEntities();
const failed = computed(() => entities.lists.boardAccount.flatMap((account) => { const error = store.errorOf(account.id); return error ? [{ account, error }] : []; }));
</script>
<template>
  <div v-for="{ account, error } in failed" :key="account.id" role="status" class="mb-3 flex flex-wrap items-center gap-x-3 gap-y-1 rounded-md bg-danger-soft px-3 py-2">
    <TriangleAlert :size="15" class="shrink-0 text-danger" aria-hidden="true" />
    <p class="min-w-40 flex-1"><span class="font-semibold">{{ account.name }}: {{ t(`errors.${error.code}.title`) }}</span> <span class="text-muted">{{ t(`errors.${error.code}.action`) }}</span></p>
    <button type="button" class="btn" :disabled="store.busy" @click="store.ask(account.id, false)">{{ t("common.retry") }}</button>
  </div>
</template>
