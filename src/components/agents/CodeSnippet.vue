<script setup lang="ts">
import { Check, Copy } from "@lucide/vue";
import { onBeforeUnmount, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import { copyText } from "@/lib/clipboard";
import { useUi } from "@/stores/ui";
/** Text to copy into another program. */
const props = defineProps<{ code: string }>();
const { t } = useI18n();
const copied = ref(false);
let timer: ReturnType<typeof setTimeout> | undefined;
async function copy() {
  try {
    await copyText(props.code);
    copied.value = true;
    clearTimeout(timer);
    timer = setTimeout(() => (copied.value = false), 1800);
  } catch (e) {
    useUi().fail(e);
  }
}
onBeforeUnmount(() => clearTimeout(timer));
</script>
<template>
  <div class="flex items-start rounded-md border border-line bg-raised">
    <pre class="selectable min-w-0 flex-1 whitespace-pre-wrap break-words px-2.5 py-1.5 font-mono text-xs [overflow-wrap:anywhere]">{{ code }}</pre>
    <IconButton class="m-0.5" :icon="copied ? Check : Copy" :size="14" :label="t(copied ? 'agents.install.copied' : 'agents.install.copy')" @click="copy" />
    <span class="sr-only" role="status">{{ copied ? t("agents.install.copied") : "" }}</span>
  </div>
</template>
