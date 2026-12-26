<script setup lang="ts">
import { CloudOff, KeyRound, TriangleAlert } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { AppError } from "@/ipc/bindings/AppError";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import { healthOf } from "@/lib/forge/accounts";
import { timeAgo } from "@/lib/observe/explore-rows";
import { useUi } from "@/stores/ui";

/** One line about an account that is not answering as it should. What was already loaded stays below it. */
const props = defineProps<{ account: ForgeAccount; error: AppError; at: number | null; busy?: boolean }>();
defineEmits<{ retry: [] }>();
const { t } = useI18n();
const ui = useUi();
const health = computed(() => healthOf(props.error));
const icon = computed(() => (health.value === "offline" ? CloudOff : health.value === "refused" ? KeyRound : TriangleAlert));
</script>
<template>
  <div role="status" class="mb-3 flex flex-wrap items-center gap-x-3 gap-y-1 rounded-md px-3 py-2" :class="health === 'offline' ? 'bg-panel' : 'bg-danger-soft'">
    <component :is="icon" :size="15" class="shrink-0" :class="health === 'offline' ? 'text-muted' : 'text-danger'" aria-hidden="true" />
    <p class="min-w-40 flex-1">
      <span class="font-semibold">{{ account.name }}: {{ health === "failed" ? t(`errors.${error.code}.title`) : t(`forge.health.${health}`) }}</span>
      <span class="text-muted"> {{ health === "failed" ? error.message : t(`forge.health.${health}Hint`) }}<template v-if="at"> {{ t("forge.health.asOf", { when: timeAgo(at) }) }}</template></span>
    </p>
    <button v-if="health === 'refused'" type="button" class="btn" @click="ui.open('forgeAccount', { value: account })">{{ t("forge.account.newToken") }}</button>
    <button type="button" class="btn" :disabled="busy" @click="$emit('retry')">{{ t("common.retry") }}</button>
  </div>
</template>
