<script setup lang="ts">
import { computed, onBeforeUnmount, ref, shallowRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiSearch from "@/components/ui/UiSearch.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { ForgeAccount } from "@/ipc/bindings/ForgeAccount";
import type { PullRole } from "@/ipc/bindings/PullRole";
import type { PullState } from "@/ipc/bindings/PullState";
import type { PullSummary } from "@/ipc/bindings/PullSummary";
import { forgePulls } from "@/ipc/commands";
import { useLoad } from "@/lib/forge/load";
import { useRefreshClock } from "@/lib/observe/refresh";
import AccountState from "./AccountState.vue";
import PullRow from "./PullRow.vue";

/** The pulls of one account. Use a `key`: the account does not change. */
const props = defineProps<{ account: ForgeAccount; visible: boolean }>();
const { t } = useI18n();
const role = ref<PullRole>("author");
const state = ref<PullState>("open");
const text = ref("");
const project = ref("");
const roles = computed(() => (["author", "reviewer", "assignee", "any"] as const).map((value) => ({ value, label: t(`forge.role.${value}`) })));
const states = computed(() => (["open", "merged", "closed"] as const).map((value) => ({ value, label: t(`forge.state.${value}`) })));

const items = shallowRef<PullSummary[] | null>(null);
const next = ref<string | null>(null);
/** More than the first page is on screen: the automatic refresh would throw the rest away. */
const grown = ref(false);
let cursor: string | null = null;
const { data, error, at, busy, load } = useLoad(async (connect, opId) => {
  const from = cursor;
  const filter = { role: role.value, state: state.value, project: project.value.trim() || null, text: text.value.trim(), cursor: from };
  return { from, page: await forgePulls(props.account.id, filter, connect, opId) };
});
watch(data, (answer) => {
  if (!answer) return;
  items.value = answer.from ? [...(items.value ?? []), ...answer.page.items] : answer.page.items;
  next.value = answer.page.next;
  grown.value = !!answer.from;
});
function ask(from: string | null, auto = false) {
  cursor = from;
  return load(auto);
}
/** Another question: what is on screen is not its answer. */
function restart() {
  clearTimeout(timer);
  items.value = null;
  next.value = null;
  void ask(null);
}
let timer: ReturnType<typeof setTimeout> | undefined;
watch([text, project], () => {
  clearTimeout(timer);
  timer = setTimeout(restart, 350);
});
watch([role, state], restart);
onBeforeUnmount(() => clearTimeout(timer));
useRefreshClock(ref(60), computed(() => props.visible && !grown.value), () => !busy.value && void ask(null, true));
restart();
defineExpose({ refresh: () => ask(null) });
</script>
<template>
  <div class="mb-3 flex flex-wrap items-center gap-2">
    <UiSelect v-model="role" class="w-44!" :options="roles" :label="t('forge.role.label')" />
    <UiSelect v-model="state" class="w-32!" :options="states" :label="t('forge.state.label')" />
    <UiSearch v-model="text" :label="t('forge.pull.search')" />
    <input v-model="project" type="text" class="field w-56! font-mono" spellcheck="false" autocomplete="off" :placeholder="t('forge.pull.project')" :aria-label="t('forge.pull.project')" />
  </div>
  <AccountState v-if="error" :account="account" :error="error" :at="items && at" :busy="busy" @retry="ask(null)" />
  <template v-if="items">
    <UiEmpty v-if="!items.length" small :title="t('forge.pull.none')" :body="t('forge.pull.noneBody')" />
    <ul v-else class="border-t border-line"><PullRow v-for="p in items" :key="`${p.reference.project}!${p.reference.number}`" :pull="p" :account="account" /></ul>
    <button v-if="next" type="button" class="btn mt-3" :disabled="busy" @click="ask(next)"><UiSpinner v-if="busy" />{{ t("forge.pull.more") }}</button>
  </template>
  <p v-else-if="busy" role="status" class="flex items-center gap-2 py-6 text-muted"><UiSpinner />{{ t("common.loading") }}</p>
</template>
