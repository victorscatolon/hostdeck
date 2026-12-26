<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import TokenExpiry from "@/components/accounts/TokenExpiry.vue";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { ForgeCapabilities } from "@/ipc/bindings/ForgeCapabilities";
import { forgeCapabilities } from "@/ipc/commands";
import { expiryState } from "@/lib/accounts/expiry";
import { useUi } from "@/stores/ui";

/** When the token ends, and what to do about it when it is near. */
const props = defineProps<{ account: ForgeAccount }>();
const { t } = useI18n();
const ui = useUi();
const able = ref<ForgeCapabilities | null>(null);
forgeCapabilities(props.account.kind).then((c) => (able.value = c), () => undefined);
/** One that has already ended cannot replace itself. */
const renews = computed(() => !!able.value?.rotateToken && expiryState(props.account.tokenExpiresOn) === "soon");
const go = () => (renews.value ? ui.open("forgeRenew", { account: props.account }) : ui.open("forgeAccount", { value: props.account }));
</script>
<template>
  <TokenExpiry :date="account.tokenExpiresOn"><button type="button" class="btn" @click="go">{{ t(renews ? "forge.renew.open" : "forge.account.newToken") }}</button></TokenExpiry>
</template>
