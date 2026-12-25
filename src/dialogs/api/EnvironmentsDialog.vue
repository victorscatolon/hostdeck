<script setup lang="ts">
import { ref } from "vue";
import EnvironmentsEditor from "@/components/api/environments/EnvironmentsEditor.vue";
import UiDialog from "@/components/ui/UiDialog.vue";
import type { DialogMap } from "@/stores/ui";
defineProps<DialogMap["apiEnvironments"]>();
const emit = defineEmits<{ close: [] }>();
const editor = ref<InstanceType<typeof EnvironmentsEditor> | null>(null);
const close = async () => (await editor.value?.canClose()) !== false && emit("close");
</script>
<template>
  <UiDialog :title="$t('api.shell.environment.title')" :description="$t('api.shell.environment.body')" :width="980" @close="close">
    <div class="-mx-5 -mb-4 h-[62vh] border-t border-line"><EnvironmentsEditor ref="editor" :collection-id="collectionId" :environment-id="environmentId" /></div>
  </UiDialog>
</template>
