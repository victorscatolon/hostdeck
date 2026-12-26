<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiSearch from "@/components/ui/UiSearch.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { IssueRole } from "@/ipc/bindings/IssueRole";
import { forgeIssues } from "@/ipc/commands";
import { usePages } from "@/lib/forge/pages";
import IssueRow from "./IssueRow.vue";
import PagedList from "./PagedList.vue";

/** The issues of one account, or of one of its projects. Use a `key`: neither changes. */
const props = defineProps<{ account: ForgeAccount; visible: boolean; project?: string }>();
const { t } = useI18n();
const role = ref<IssueRole>(props.project ? "any" : "assignee");
const state = ref<"open" | "closed">("open");
const text = ref("");
const typed = ref("");
const where = computed(() => props.project ?? (typed.value.trim() || null));
// Without a project, "all" would be everything the site has: the service refuses it.
const roles = computed(() => (["assignee", "author", ...(where.value ? ["any" as const] : [])] as const).map((value) => ({ value, label: t(`forge.issueRole.${value}`) })));
watch(where, (project) => !project && role.value === "any" && (role.value = "assignee"));
const states = computed(() => (["open", "closed"] as const).map((value) => ({ value, label: t(`forge.issueState.${value}`) })));
const { items, next, error, at, busy, refresh, more } = usePages(
  (cursor, connect, opId) => forgeIssues(props.account.id, { role: role.value, closed: state.value === "closed", project: where.value, text: text.value.trim(), cursor }, connect, opId),
  { fields: [role, state], typed: [text, typed], visible: () => props.visible },
);
defineExpose({ refresh });
</script>
<template>
  <div class="mb-3 flex flex-wrap items-center gap-2">
    <UiSelect v-model="role" class="w-44!" :options="roles" :label="t('forge.role.label')" />
    <UiSelect v-model="state" class="w-32!" :options="states" :label="t('forge.state.label')" />
    <UiSearch v-model="text" :label="t('forge.pull.search')" />
    <input v-if="!project" v-model="typed" type="text" class="field w-56! font-mono" spellcheck="false" autocomplete="off" :placeholder="t('forge.pull.project')" :aria-label="t('forge.pull.project')" />
  </div>
  <PagedList :account="account" :error="error" :at="items && at" :busy="busy" :count="items?.length ?? null" :next="next" @retry="refresh" @more="more">
    <IssueRow v-for="i in items" :key="`${i.reference.project}#${i.reference.number}`" :issue="i" :account="account" />
  </PagedList>
</template>
