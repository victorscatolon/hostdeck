<script setup lang="ts">
import UiDialog from "@/components/ui/UiDialog.vue";
import { computed } from "vue";
import type { HostKeyInfo } from "@/ipc/bindings/HostKeyInfo";
const props = defineProps<{ info: HostKeyInfo }>();
const command = computed(() => {
  const kind = /ed25519|ecdsa|rsa|dss/.exec(props.info.algorithm)?.[0] ?? "ed25519";
  return `ssh-keygen -lf /etc/ssh/ssh_host_${kind === "dss" ? "dsa" : kind}_key.pub`;
});
defineEmits<{ answer: [accept: boolean] }>();
</script>
<template>
  <UiDialog :title="$t('hostKey.newTitle')" :description="$t('hostKey.newBody')" :width="580" @close="$emit('answer', false)">
    <dl class="selectable grid grid-cols-[auto_1fr] gap-x-4 gap-y-2">
      <dt class="text-muted">{{ $t("hostKey.server") }}</dt><dd class="font-mono">{{ info.address }}:{{ info.port }}</dd>
      <dt class="text-muted">{{ $t("hostKey.algorithm") }}</dt><dd class="font-mono">{{ info.algorithm }}</dd>
      <dt class="text-muted">{{ $t("hostKey.fingerprint") }}</dt><dd class="break-all font-mono font-semibold" data-test="fingerprint">{{ info.fingerprint }}</dd>
    </dl>
    <p class="mt-4 text-muted">{{ $t("hostKey.newHow") }}</p>
    <pre class="mt-1.5 overflow-x-auto rounded-md border border-line bg-raised px-2.5 py-1.5 font-mono text-xs">{{ command }}</pre>
    <template #footer>
      <button type="button" class="btn" @click="$emit('answer', false)">{{ $t("hostKey.reject") }}</button>
      <button type="button" class="btn btn-primary" @click="$emit('answer', true)">{{ $t("hostKey.accept") }}</button>
    </template>
  </UiDialog>
</template>
