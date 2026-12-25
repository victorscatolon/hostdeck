<script setup lang="ts">
import { ref } from "vue";
import { useI18n } from "vue-i18n";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiError from "@/components/ui/UiError.vue";
import { sshForgetHostKey } from "@/ipc/commands";
import { useSubmit } from "@/lib/use-form";
import { useUi, type DialogMap } from "@/stores/ui";
const props = defineProps<DialogMap["hostKeyChanged"]>();
const emit = defineEmits<{ close: [] }>();
const { busy, error: failure, submit } = useSubmit();
const { t } = useI18n();
const verified = ref(false);
/** The core sends "expected ALG FP\nreceived ALG FP"; otherwise, shows the text as it came. */
const keys = /^expected (.+)\nreceived (.+)$/.exec(props.error.detail ?? "");
const forget = () =>
  submit(async () => {
    await sshForgetHostKey(props.knownAs ?? props.host.address, props.host.port);
    useUi().info(t("hostKey.forgotten"), t("hostKey.forgottenBody"));
    emit("close");
    props.retry?.();
  });
</script>
<template>
  <UiDialog :title="$t('hostKey.changedTitle', { name: host.name })" :description="$t('hostKey.changedBody')" :width="540" tone="danger" @close="$emit('close')">
    <div class="selectable rounded-md bg-danger-soft px-3 py-2.5 font-mono text-xs [overflow-wrap:anywhere]">
      <p class="font-semibold">{{ host.address }}:{{ host.port }}</p>
      <dl v-if="keys" class="mt-2 grid gap-2">
        <div><dt class="font-sans text-muted">{{ $t("hostKey.expected") }}</dt><dd>{{ keys[1] }}</dd></div>
        <div><dt class="font-sans text-muted">{{ $t("hostKey.received") }}</dt><dd>{{ keys[2] }}</dd></div>
      </dl>
      <p v-else class="mt-1 whitespace-pre-wrap">{{ [error.message, error.detail].filter(Boolean).join("\n") }}</p>
    </div>
    <p class="mt-3 text-muted">{{ $t("hostKey.changedHow") }}</p>
    <UiCheck v-model="verified" class="mt-3" :label="$t('hostKey.changedConfirm')" />
    <UiError v-if="failure" class="mt-3" :error="failure" inline />
    <template #footer>
      <button type="button" class="btn btn-danger" :disabled="!verified || busy" @click="forget">{{ $t("hostKey.forget") }}</button>
      <button type="button" class="btn btn-primary" @click="$emit('close')">{{ $t("hostKey.keepBlocked") }}</button>
    </template>
  </UiDialog>
</template>
