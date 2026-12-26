<script setup lang="ts">
import { useI18n } from "vue-i18n";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import AccountState from "./AccountState.vue";

/** What surrounds the rows: waiting, failure, nothing found and the next page. */
defineProps<{ account: ForgeAccount; error: AppError | null; at: number | null; busy: boolean; /** `null` before the first answer. */ count: number | null; next?: string | null; empty?: string }>();
const emit = defineEmits<{ retry: []; more: [] }>();
const { t } = useI18n();
</script>
<template>
  <AccountState v-if="error" :account="account" :error="error" :at="at" :busy="busy" @retry="emit('retry')" />
  <template v-if="count !== null">
    <UiEmpty v-if="!count" small :title="t('forge.pull.none')" :body="empty ?? t('forge.pull.noneBody')" />
    <ul v-else class="border-t border-line"><slot /></ul>
    <button v-if="next" type="button" class="btn mt-3" :disabled="busy" @click="emit('more')"><UiSpinner v-if="busy" />{{ t("forge.pull.more") }}</button>
  </template>
  <p v-else-if="busy" role="status" class="flex items-center gap-2 py-6 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
</template>
