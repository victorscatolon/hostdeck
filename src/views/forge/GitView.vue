<script setup lang="ts">
import { GitMerge, Plus, RefreshCw } from "@lucide/vue";
import { computed, onBeforeUnmount, ref, useTemplateRef, watch } from "vue";
import { useI18n } from "vue-i18n";
import SegmentedTabs from "@/components/api/fields/SegmentedTabs.vue";
import AccountList from "@/components/forge/AccountList.vue";
import InboxView from "@/components/forge/InboxView.vue";
import PullList from "@/components/forge/PullList.vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import ViewPage from "@/components/ViewPage.vue";
import { useDocumentVisible } from "@/lib/observe/refresh";
import { useEntities } from "@/stores/entities";
import { useForge } from "@/stores/forge";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

const props = defineProps<{ leafId: string; visible: boolean; active: boolean }>();
const { t } = useI18n();
const entities = useEntities();
const forge = useForge();
const ui = useUi();
const windowVisible = useDocumentVisible();
const shown = computed(() => props.visible && windowVisible.value);

type View = "inbox" | "pulls" | "accounts";
const view = ref<View>("inbox");
const views = computed(() => (["inbox", "pulls", "accounts"] as const).map((id) => ({ id, label: t(`forge.view.${id}`), mark: id === "inbox" ? forge.count : null })));
const accounts = computed(() => entities.lists.forgeAccount);
/** Empty is all of them, which only the inbox can show. */
const chosen = ref("");
const picked = computed(() => accounts.value.find((a) => a.id === chosen.value));
const filtered = computed(() => (picked.value ? [picked.value] : accounts.value));
const single = computed(() => picked.value ?? accounts.value[0]);
const options = computed(() => [...(view.value === "inbox" ? [{ value: "", label: t("forge.account.all") }] : []), ...accounts.value.map((a) => ({ value: a.id, label: a.name }))]);
const selected = computed({ get: () => (view.value === "inbox" ? (picked.value?.id ?? "") : (single.value?.id ?? "")), set: (id) => (chosen.value = id) });

let leave: (() => void) | null = null;
watch(() => shown.value && view.value === "inbox", (now) => {
  leave?.();
  leave = now ? forge.view() : null;
}, { immediate: true });

const list = useTemplateRef<InstanceType<typeof PullList>>("list");
function refresh() {
  if (view.value === "pulls") list.value?.refresh();
  else void forge.refresh();
}
const add = useTemplateRef<HTMLButtonElement>("add");
const unregister = useTabs().register(props.leafId, { focus: () => add.value?.focus() });
onBeforeUnmount(() => {
  leave?.();
  unregister();
});
</script>
<template>
  <ViewPage :title="t('nav.git')" :empty="entities.loaded && !accounts.length">
    <template #empty>
      <UiEmpty fill :icon="GitMerge" :title="t('forge.none')" :body="t('forge.noneBody')">
        <button ref="add" type="button" class="btn btn-primary" @click="ui.open('forgeAccount', {})"><Plus :size="14" aria-hidden="true" />{{ t("forge.account.add") }}</button>
      </UiEmpty>
    </template>
    <template #start>
      <SegmentedTabs v-model="view" :items="views" :label="t('nav.git')" />
      <UiSelect v-if="view !== 'accounts' && accounts.length > 1" v-model="selected" class="w-48!" :options="options" :label="t('forge.account.label')" />
    </template>
    <template #actions>
      <IconButton v-if="view !== 'accounts'" :icon="RefreshCw" :label="t('forge.refresh')" @click="refresh" />
      <button ref="add" type="button" class="btn" @click="ui.open('forgeAccount', {})"><Plus :size="14" aria-hidden="true" />{{ t("forge.account.add") }}</button>
    </template>
    <InboxView v-if="view === 'inbox'" :accounts="filtered" />
    <PullList v-else-if="view === 'pulls' && single" ref="list" :key="single.id" :account="single" :visible="shown" />
    <AccountList v-else-if="view === 'accounts'" :accounts="accounts" />
  </ViewPage>
</template>
