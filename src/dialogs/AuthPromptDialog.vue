<script setup lang="ts">
import { ref } from "vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiField from "@/components/ui/UiField.vue";
import type { AuthPrompt } from "@/ipc/bindings/AuthPrompt";
const props = defineProps<{ prompt: AuthPrompt }>();
const emit = defineEmits<{ answer: [answers: string[] | null] }>();
const answers = ref(props.prompt.prompts.map(() => ""));
function send() {
  emit("answer", [...answers.value]);
  answers.value = answers.value.map(() => "");
}
</script>
<template>
  <UiDialog :title="$t('authPrompt.title', { name: prompt.hostLabel })" :description="prompt.name || $t('authPrompt.body')" :width="420" @close="$emit('answer', null)">
    <p v-if="prompt.instructions" class="selectable mb-3 whitespace-pre-wrap">{{ prompt.instructions }}</p>
    <form id="auth-form" class="flex flex-col gap-3" @submit.prevent="send">
      <UiField v-for="(p, i) in prompt.prompts" :key="i" v-slot="{ id }" :label="p.label.replace(/:\s*$/, '')">
        <input :id="id" v-model="answers[i]" :type="p.echo ? 'text' : 'password'" class="field h-8" autocomplete="one-time-code" spellcheck="false" />
      </UiField>
    </form>
    <template #footer>
      <button type="button" class="btn" @click="$emit('answer', null)">{{ $t("common.cancel") }}</button>
      <button type="submit" form="auth-form" class="btn btn-primary">{{ $t("authPrompt.send") }}</button>
    </template>
  </UiDialog>
</template>
