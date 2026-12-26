<script setup lang="ts">
import { Star } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiSearch from "@/components/ui/UiSearch.vue";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { ForgeProject } from "@/ipc/bindings/ForgeProject";
import { forgeProjects } from "@/ipc/commands";
import { usePages } from "@/lib/forge/pages";
import { timeAgo } from "@/lib/observe/explore-rows";
import PagedList from "./PagedList.vue";

/** Use a `key`: the account does not change. */
const props = defineProps<{ account: ForgeAccount; visible: boolean }>();
const emit = defineEmits<{ open: [project: ForgeProject] }>();
const { t } = useI18n();
const text = ref("");
const { items, error, at, busy, refresh } = usePages(async (_cursor, connect, opId) => ({ items: await forgeProjects(props.account.id, text.value.trim(), connect, opId), next: null }), { fields: [], typed: [text], visible: () => props.visible });
/** The starred ones first, each part by the last activity. */
const sorted = computed(() => [...(items.value ?? [])].sort((a, b) => Number(b.starred) - Number(a.starred)));
defineExpose({ refresh });
</script>
<template>
  <div class="mb-3 flex"><UiSearch v-model="text" :label="t('forge.project.search')" /></div>
  <PagedList :account="account" :error="error" :at="items && at" :busy="busy" :count="items?.length ?? null" :empty="t('forge.project.none')" @retry="refresh">
    <li v-for="p in sorted" :key="p.path" class="border-b border-line">
      <button type="button" class="flex w-full items-center gap-3 rounded-sm px-1.5 py-2 text-left hover:bg-hover focus-visible:-outline-offset-2" @click="emit('open', p)">
        <span class="w-3.5 shrink-0 text-muted"><template v-if="p.starred"><Star :size="13" fill="currentColor" aria-hidden="true" /><span class="sr-only">{{ t("forge.project.starred") }}</span></template></span>
        <span class="min-w-0 flex-1"><span class="block truncate font-semibold">{{ p.name }}</span><span class="block truncate font-mono text-xs text-muted">{{ p.path }}</span></span>
        <span v-if="p.updatedAt" class="shrink-0 text-xs text-muted">{{ timeAgo(p.updatedAt) }}</span>
      </button>
    </li>
  </PagedList>
</template>
