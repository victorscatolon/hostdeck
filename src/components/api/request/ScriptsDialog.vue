<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ApiScriptText } from "@/ipc/bindings/ApiScriptText";
import { apiScripts, apiScriptsAllow } from "@/ipc/commands";
import { useSubmit } from "@/lib/use-form";
import { useApi } from "@/stores/api";

const props = defineProps<{ collectionId: string; onAllowed?: () => void }>();
const emit = defineEmits<{ close: []; answer: [allow: boolean] }>();
const { t } = useI18n();
const api = useApi();
const { busy, error, submit } = useSubmit();
const scripts = ref<ApiScriptText[] | null>(null);
const load = () => submit(async () => void (scripts.value = await apiScripts(props.collectionId)));
onMounted(load);
const answer = (allow: boolean) =>
  submit(async () => {
    await apiScriptsAllow(props.collectionId, allow);
    await api.loadTree(props.collectionId);
    if (allow) props.onAllowed?.();
    emit("answer", allow);
    emit("close");
  });
</script>
<template>
  <UiDialog :title="t('api.pane.scripts.allowTitle', { name: api.collectionById.get(collectionId)?.name ?? '' })" :description="t('api.pane.scripts.allowBody')" :width="720" @close="emit('close')">
    <UiError v-if="error" class="mb-3" :error="error" inline @retry="load" />
    <p v-if="!scripts && busy" class="flex items-center gap-2 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
    <template v-else-if="scripts">
      <p class="mb-2 text-xs text-muted">{{ t("api.pane.scripts.count", { n: scripts.length }, scripts.length) }}</p>
      <ol class="border-t border-line">
        <li v-for="(s, i) in scripts" :key="i" class="border-b border-line py-2">
          <p class="flex gap-2 text-xs"><span class="font-semibold">{{ s.place || t("api.pane.scripts.ofCollection") }}</span><span class="text-muted">{{ t(`api.pane.scripts.${s.stage}`) }}</span></p>
          <pre class="mt-1 max-h-56 overflow-auto font-mono text-xs leading-relaxed" tabindex="0">{{ s.source }}</pre>
        </li>
      </ol>
    </template>
    <template #footer>
      <button type="button" class="btn" :disabled="busy" @click="answer(false)">{{ t("api.pane.scripts.refuse") }}</button>
      <button type="button" class="btn btn-primary" :disabled="busy || !scripts" @click="answer(true)">{{ t("api.pane.scripts.allow") }}</button>
    </template>
  </UiDialog>
</template>
