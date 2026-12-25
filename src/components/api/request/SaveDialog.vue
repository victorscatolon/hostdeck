<script setup lang="ts">
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import UiDialog from "@/components/ui/UiDialog.vue";
import UiField from "@/components/ui/UiField.vue";
import UiSelect from "@/components/ui/UiSelect.vue";
import type { ApiFolder } from "@/ipc/bindings/ApiFolder";
import { folderPath } from "@/lib/api/tree";

const props = defineProps<{ name: string; folderId: string | null; folders: ApiFolder[]; closing?: boolean }>();
const emit = defineEmits<{ close: []; save: [name: string, folderId: string | null]; discard: [] }>();
const { t } = useI18n();
const name = ref(props.name);
const folder = ref(props.folders.some((f) => f.id === props.folderId) ? props.folderId! : "");
const folders = computed(() => [
  { value: "", label: t("api.pane.save.root") },
  ...props.folders.map((f) => ({ value: f.id, label: folderPath(props.folders, f.id).map((x) => x.name).join(" / ") })).sort((a, b) => a.label.localeCompare(b.label)),
]);
const submit = () => name.value.trim() && emit("save", name.value.trim(), folder.value || null);
</script>
<template>
  <UiDialog :title="t('api.pane.save.title')" :description="closing ? t('api.pane.save.closing') : undefined" :width="440" @close="emit('close')">
    <form id="api-save" class="grid gap-3" @submit.prevent="submit">
      <UiField v-slot="{ id }" :label="t('common.name')"><input :id="id" v-model="name" type="text" class="field" autocomplete="off" spellcheck="false" autofocus @focus="($event.target as HTMLInputElement).select()" /></UiField>
      <UiField v-slot="{ id }" :label="t('api.pane.save.folder')"><UiSelect :id="id" v-model="folder" :options="folders" /></UiField>
    </form>
    <template #footer>
      <button v-if="closing" type="button" class="btn mr-auto" @click="emit('discard')">{{ t("api.pane.save.discard") }}</button>
      <button type="button" class="btn" @click="emit('close')">{{ t("common.cancel") }}</button>
      <button type="submit" form="api-save" class="btn btn-primary" :disabled="!name.trim()">{{ t("common.save") }}</button>
    </template>
  </UiDialog>
</template>
