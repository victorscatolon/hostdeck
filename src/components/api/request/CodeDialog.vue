<script setup lang="ts">
import { Copy } from "@lucide/vue";
import { computed, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import ApiError from "../fields/ApiError.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { ApiCall } from "@/ipc/bindings/ApiCall";
import type { ApiCodeTarget } from "@/ipc/bindings/ApiCodeTarget";
import type { AppError } from "@/ipc/bindings/AppError";
import { apiCode, apiCodeTargets } from "@/ipc/commands";
import { copyText } from "@/lib/clipboard";
import { toAppError } from "@/lib/errors";
import { useUi } from "@/stores/ui";

const props = defineProps<{ call: ApiCall }>();
const emit = defineEmits<{ close: [] }>();
const { t } = useI18n();
const ui = useUi();
const targets = ref<ApiCodeTarget[]>([]);
const REMEMBER = "api.codeTarget";
const target = ref(localStorage.getItem(REMEMBER) ?? "curl");
const secrets = ref(false);
const code = ref("");
const error = ref<AppError | null>(null);
const options = computed(() => targets.value.map((x) => ({ value: x.id, label: x.name })));
let turn = 0;
async function load() {
  const mine = ++turn;
  error.value = null;
  try {
    if (!targets.value.length) {
      targets.value = await apiCodeTargets();
      if (!targets.value.some((x) => x.id === target.value)) target.value = targets.value[0]?.id ?? "curl";
    }
    const text = await apiCode(props.call, target.value, secrets.value);
    if (mine === turn) code.value = text;
  } catch (e) {
    if (mine === turn) error.value = toAppError(e);
  }
}
onMounted(load);
watch([target, secrets], () => {
  localStorage.setItem(REMEMBER, target.value);
  void load();
});
const copy = () => copyText(code.value).then(() => ui.ok(t("secret.copied")), ui.fail);
</script>
<template>
  <UiDialog :title="t('api.pane.code.title')" :width="700" @close="emit('close')">
    <div class="mb-2 flex items-center gap-4"><UiSelect v-model="target" class="w-56!" :options="options" :label="t('api.pane.code.target')" /><UiCheck v-model="secrets" :label="t('api.pane.code.secrets')" /></div>
    <p v-if="secrets" role="note" class="mb-2 text-xs text-danger">{{ t("api.pane.code.secretsHint") }}</p>
    <ApiError v-if="error" :error="error" @retry="load" />
    <pre v-else class="h-[42vh] overflow-auto rounded-md border border-line bg-raised px-3 py-2 font-mono text-xs leading-relaxed" tabindex="0" :aria-label="t('api.pane.code.title')">{{ code }}</pre>
    <template #footer><button type="button" class="btn" @click="emit('close')">{{ t("common.close") }}</button><button type="button" class="btn btn-primary" :disabled="!code || !!error" @click="copy"><Copy :size="13" aria-hidden="true" />{{ t("common.copy") }}</button></template>
  </UiDialog>
</template>
