<script setup lang="ts">
import UiDialog from "@/components/ui/UiDialog.vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import type { HostKeyInfo } from "@/ipc/bindings/HostKeyInfo";
import { useEntities } from "@/stores/entities";
const props = defineProps<{ info: HostKeyInfo }>();
/** Certificate of an FTPS or RDP server, without a recognised authority. */
const certificate = computed(() => props.info.algorithm === "X.509");
/** Through an SSH host, the core keeps the certificate under "<host id>/<address>". */
const server = computed(() => {
  const { address, port } = props.info;
  const at = address.indexOf("/");
  const host = at > 0 ? useEntities().hostById.get(address.slice(0, at)) : undefined;
  return host ? `${address.slice(at + 1)}:${port} ${t("db.via", { host: host.name })}` : `${address}:${port}`;
});
const command = computed(() => {
  if (certificate.value) return `openssl x509 -noout -fingerprint -sha256 -in ${t("hostKey.certificate")}.pem`;
  const kind = /ed25519|ecdsa|rsa|dss/.exec(props.info.algorithm)?.[0] ?? "ed25519";
  return `ssh-keygen -lf /etc/ssh/ssh_host_${kind === "dss" ? "dsa" : kind}_key.pub`;
});
const { t } = useI18n();
defineEmits<{ answer: [accept: boolean] }>();
</script>
<template>
  <UiDialog :title="$t('hostKey.newTitle')" :description="$t(certificate ? 'hostKey.certBody' : 'hostKey.newBody')" :width="580" @close="$emit('answer', false)">
    <dl class="selectable grid grid-cols-[auto_1fr] gap-x-4 gap-y-2">
      <dt class="text-muted">{{ $t("hostKey.server") }}</dt><dd class="font-mono">{{ server }}</dd>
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
