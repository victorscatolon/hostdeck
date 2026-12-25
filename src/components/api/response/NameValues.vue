<script setup lang="ts">
import { Copy } from "@lucide/vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import { copyText } from "@/lib/clipboard";
import { useUi } from "@/stores/ui";
defineProps<{ rows: { name: string; value: string }[]; label: string }>();
const { t } = useI18n();
const ui = useUi();
const copy = (value: string) => copyText(value).then(() => ui.ok(t("secret.copied")), ui.fail);
</script>
<template>
  <table class="w-full table-fixed text-left font-mono text-xs" :aria-label="label">
    <tbody>
      <tr v-for="(r, i) in rows" :key="i" class="group border-b border-line align-top">
        <th scope="row" class="selectable w-[34%] px-3 py-1.5 font-normal text-muted [overflow-wrap:anywhere]">{{ r.name }}</th>
        <td class="selectable px-2 py-1.5 [overflow-wrap:anywhere]">{{ r.value }}</td>
        <td class="w-8"><IconButton class="size-[22px]! mt-0.5 opacity-0 focus-visible:opacity-100 group-hover:opacity-100" :icon="Copy" :size="12" :label="t('api.pane.response.copyOf', { name: r.name })" @click="copy(r.value)" /></td>
      </tr>
    </tbody>
  </table>
</template>
