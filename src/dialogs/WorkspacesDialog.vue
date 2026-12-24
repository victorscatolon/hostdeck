<script setup lang="ts">
import { LayoutGrid, Save, Trash2 } from "@lucide/vue";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import UiError from "@/components/ui/UiError.vue";
import type { Workspace } from "@/ipc/bindings/Workspace";
import { formatDate } from "@/lib/format";
import { useSubmit } from "@/lib/use-form";
import { parseLayout } from "@/lib/workspace";
import { openWorkspace, saveWorkspace } from "@/lib/workspaces";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";
const emit = defineEmits<{ close: [] }>();
const entities = useEntities();
const ui = useUi();
const tabs = useTabs();
const { t } = useI18n();
const { busy, error, submit } = useSubmit();
const name = ref("");
const list = computed(() => [...entities.lists.workspace].sort((a, b) => b.updatedAt - a.updatedAt));
const count = (w: Workspace) => parseLayout(w.layout)?.tabs.length ?? 0;
const create = () => name.value.trim() && submit(async () => { await saveWorkspace(name.value.trim()); name.value = ""; });
async function overwrite(w: Workspace) {
  if (await ui.confirm({ title: t("workspaces.overwriteTitle", { name: w.name }), body: t("workspaces.overwriteBody"), confirmLabel: t("workspaces.overwrite") }))
    await submit(() => saveWorkspace(w.name, w));
}
async function remove(w: Workspace) {
  if (await ui.confirm({ title: t("workspaces.deleteTitle", { name: w.name }), body: t("common.cannotUndo"), confirmLabel: t("common.delete"), danger: true }))
    await submit(() => entities.remove("workspace", w.id));
}
async function load(w: Workspace) {
  emit("close");
  await openWorkspace(w);
}
</script>
<template>
  <UiDialog :title="t('workspaces.title')" :description="t('workspaces.body')" :width="520" @close="emit('close')">
    <form class="mb-4 flex gap-2" @submit.prevent="create">
      <input v-model="name" type="text" class="field" :placeholder="t('workspaces.namePlaceholder')" :aria-label="t('common.name')" />
      <button type="submit" class="btn btn-primary" :disabled="busy || !name.trim() || tabs.tabs.length < 2">{{ t("workspaces.saveCurrent") }}</button>
    </form>
    <p v-if="tabs.tabs.length < 2" class="-mt-2 mb-3 text-xs text-muted">{{ t("workspaces.nothingOpen") }}</p>
    <UiError v-if="error" class="mb-3" :error="error" inline />
    <UiEmpty v-if="!list.length" small :icon="LayoutGrid" :title="t('workspaces.empty')" />
    <ul v-else class="max-h-[44vh] overflow-y-auto rounded-md border border-line">
      <li v-for="w in list" :key="w.id" class="flex items-center gap-1 border-b border-line px-2.5 py-1.5 last:border-0">
        <div class="min-w-0 flex-1"><p class="truncate font-medium">{{ w.name }}</p><p class="text-xs text-muted">{{ t("workspaces.tabs", { n: count(w) }, count(w)) }} · {{ formatDate(w.updatedAt) }}</p></div>
        <IconButton :icon="Save" :size="14" :label="t('workspaces.overwrite')" :disabled="tabs.tabs.length < 2" @click="overwrite(w)" />
        <IconButton :icon="Trash2" :size="14" :label="t('common.delete')" @click="remove(w)" />
        <button type="button" class="btn ml-1" @click="load(w)">{{ t("workspaces.open") }}</button>
      </li>
    </ul>
  </UiDialog>
</template>
