<script setup lang="ts">
import { ExternalLink } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiCheck from "@/components/ui/UiCheck.vue";
import UiSearch from "@/components/ui/UiSearch.vue";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { ForgeProject } from "@/ipc/bindings/ForgeProject";
import { forgeBranches } from "@/ipc/commands";
import { usePages } from "@/lib/forge/pages";
import { openWeb } from "@/lib/observe/explore-query";
import { timeAgo } from "@/lib/observe/explore-rows";
import { useUi } from "@/stores/ui";
import PagedList from "./PagedList.vue";

/** Use a `key`: neither the account nor the project changes. */
const props = defineProps<{ account: ForgeAccount; project: ForgeProject; visible: boolean }>();
const { t } = useI18n();
const ui = useUi();
const text = ref("");
const mine = ref(false);
const { items, error, at, busy, refresh } = usePages(async (_cursor, connect, opId) => ({ items: await forgeBranches(props.account.id, props.project.path, text.value.trim(), connect, opId), next: null }), { fields: [], typed: [text], visible: () => props.visible });
const shown = computed(() => items.value?.filter((b) => !mine.value || b.mine));
defineExpose({ refresh });
</script>
<template>
  <div class="mb-3 flex flex-wrap items-center gap-3">
    <UiSearch v-model="text" :label="t('forge.branch.search')" />
    <UiCheck v-model="mine" :label="t('forge.branch.mine')" />
  </div>
  <PagedList :account="account" :error="error" :at="items && at" :busy="busy" :count="shown?.length ?? null" @retry="refresh">
    <li v-for="b in shown" :key="b.name" class="flex items-center gap-3 border-b border-line px-1.5 py-2">
      <span class="min-w-0 flex-1"><span class="selectable block truncate font-mono">{{ b.name }}</span><span class="block truncate text-xs text-muted">{{ b.author }} · {{ timeAgo(b.updatedAt) }}</span></span>
      <span v-if="b.hasPull" class="shrink-0 text-xs text-muted">{{ t("forge.branch.hasPull") }}</span>
      <button v-else-if="b.name !== project.defaultBranch" type="button" class="btn shrink-0" :aria-label="t('forge.branch.newPullOf', { name: b.name })" @click="ui.open('forgePullNew', { account, project: project.path, branch: b.name })">{{ t("forge.newPull.open") }}</button>
      <IconButton :icon="ExternalLink" :size="14" :label="t('forge.openInBrowser')" @click="openWeb(b.url)" />
    </li>
  </PagedList>
</template>
