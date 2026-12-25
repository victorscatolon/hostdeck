<script setup lang="ts">
import { Copy } from "@lucide/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import { copy } from "@/lib/observe/explore-query";

const props = defineProps<{ attributes: Record<string, string> }>();
const { t } = useI18n();
const rows = computed(() => Object.entries(props.attributes).sort(([a], [b]) => a.localeCompare(b)));
</script>
<template>
  <div v-if="rows.length">
    <div class="mb-1 flex items-center gap-1">
      <h4 class="text-xs font-medium text-muted">{{ t("observe.explore.attributes") }}</h4>
      <IconButton class="size-5!" :icon="Copy" :size="12" :label="t('observe.explore.copyAttributes')" @click="copy(JSON.stringify(attributes, null, 2))" />
    </div>
    <dl class="border-t border-line text-xs">
      <div v-for="[name, value] in rows" :key="name" class="group/attr flex items-start gap-2 border-b border-line py-1">
        <dt class="selectable w-2/5 max-w-56 shrink-0 font-mono text-muted [overflow-wrap:anywhere]">{{ name }}</dt>
        <dd class="selectable min-w-0 flex-1 whitespace-pre-wrap font-mono [overflow-wrap:anywhere]">{{ value }}</dd>
        <IconButton class="-my-0.5 size-5! opacity-0 focus-visible:opacity-100 group-hover/attr:opacity-100" :icon="Copy" :size="12" :label="t('observe.explore.copyNamed', { name })" @click="copy(value)" />
      </div>
    </dl>
  </div>
</template>
