<script setup lang="ts">
import { computed, ref } from "vue";
import EnvBadge from "@/components/EnvBadge.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiField from "@/components/ui/UiField.vue";
import { useEntities } from "@/stores/entities";
import type { DialogMap } from "@/stores/ui";
const props = defineProps<DialogMap["danger"]>();
const emit = defineEmits<{ close: [] }>();
const env = computed(() => useEntities().dbEnv(props.connection.id));
const typed = ref(props.dangers.map(() => ""));
const ready = computed(() => props.dangers.every((d, i) => typed.value[i].trim() === d.confirm));
function answer(value: string[] | null) {
  if (value && !ready.value) return;
  props.resolve(value);
  emit("close");
}
const send = () => answer(typed.value.map((x) => x.trim()));
</script>
<template>
  <UiDialog :title="$t('danger.title', { n: dangers.length }, dangers.length)" :description="$t('danger.body', { name: connection.name })" :width="580" :tone="env === 'production' ? 'prod' : 'danger'" @close="answer(null)">
    <p v-if="env !== 'none'" class="mb-3 flex items-center gap-2"><EnvBadge :env="env" /><span class="font-semibold">{{ connection.name }}</span></p>
    <form id="danger-form" class="flex flex-col gap-4" @submit.prevent="send">
      <div v-for="(d, i) in dangers" :key="i">
        <p class="font-semibold text-danger">{{ $t(`danger.kind.${d.kind}`) }}</p>
        <pre class="my-1.5 max-h-36 overflow-auto whitespace-pre-wrap rounded-md border border-line bg-raised px-2.5 py-2 font-mono text-xs [overflow-wrap:anywhere]">{{ d.statement }}</pre>
        <UiField v-slot="{ id }" :label="$t('confirm.typeToConfirm', { text: d.confirm })">
          <input :id="id" v-model="typed[i]" type="text" class="field font-mono" autocomplete="off" spellcheck="false" />
        </UiField>
      </div>
    </form>
    <template #footer>
      <button type="button" class="btn" @click="answer(null)">{{ $t("common.cancel") }}</button>
      <button type="submit" form="danger-form" class="btn btn-danger" :disabled="!ready">{{ $t("danger.run") }}</button>
    </template>
  </UiDialog>
</template>
