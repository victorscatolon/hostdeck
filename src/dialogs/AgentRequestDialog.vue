<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import EnvBadge from "@/components/EnvBadge.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import type { McpAnswer } from "@/ipc/bindings/McpAnswer";
import type { McpRequest } from "@/ipc/bindings/McpRequest";
import { ACTION_ICONS } from "@/lib/agents/areas";
import { vTip } from "@/lib/tooltip";

const props = defineProps<{ request: McpRequest; /** Others behind this one. */ more: number }>();
defineEmits<{ answer: [value: McpAnswer] }>();
const i18n = useI18n();
const { t } = i18n;
const what = computed(() => {
  const key = `agents.request.tool.${props.request.tool}`;
  return i18n.te(key) ? t(key) : t(`agents.log.action.${props.request.action}`);
});
</script>
<template>
  <UiDialog strict :title="t('agents.request.title', { client: request.client })" :description="request.destructive ? t('agents.request.destructive') : undefined" :tone="request.production ? 'prod' : request.destructive ? 'danger' : undefined" :width="640" @close="$emit('answer', 'deny')">
    <dl class="grid grid-cols-[auto_1fr] items-center gap-x-4 gap-y-2">
      <dt class="text-muted">{{ t("agents.request.what") }}</dt>
      <dd class="flex min-w-0 items-center gap-2 font-medium"><component :is="ACTION_ICONS[request.action]" :size="15" class="shrink-0 text-muted" aria-hidden="true" />{{ what }}</dd>
      <dt class="text-muted">{{ t("agents.request.where") }}</dt>
      <dd class="flex min-w-0 items-center gap-2"><span class="min-w-0 truncate font-medium">{{ request.target }}</span><EnvBadge :env="request.production ? 'production' : 'none'" /><span class="text-xs text-faint">{{ t(`agents.area.${request.area}`) }}</span></dd>
    </dl>
    <pre class="selectable mt-3 max-h-[44vh] overflow-auto whitespace-pre-wrap break-words rounded-md border border-line bg-raised px-3 py-2 font-mono text-xs" tabindex="0">{{ request.detail }}</pre>
    <template #footer>
      <span v-if="more > 0" class="mr-auto text-xs text-muted">{{ t("agents.request.more", { n: more }) }}</span>
      <button type="button" class="btn" @click="$emit('answer', 'deny')">{{ t("agents.request.deny") }}</button>
      <button v-if="!request.destructive" v-tip="t('agents.request.allowItemHint')" type="button" class="btn min-w-0" @click="$emit('answer', 'allowItem')"><span class="max-w-52 truncate">{{ t("agents.request.allowItem", { name: request.target }) }}</span></button>
      <button type="button" class="btn" :class="request.destructive ? 'btn-danger' : 'btn-primary'" @click="$emit('answer', 'allow')">{{ t("agents.request.allow") }}</button>
    </template>
  </UiDialog>
</template>
