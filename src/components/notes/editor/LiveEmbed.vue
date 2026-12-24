<script setup lang="ts">
import { Code } from "@lucide/vue";
import IconButton from "@/components/ui/IconButton.vue";
import NoteEmbed from "./NoteEmbed.vue";
defineProps<{ target: string; label: string; alt: string }>();
const emit = defineEmits<{ edit: [] }>();
</script>
<template>
  <span class="md md-live-block"><NoteEmbed :target="target" :label="label" :alt="alt" /><IconButton class="md-live-edit size-[24px]!" :icon="Code" :size="14" :label="$t('notes.editor.editSource')" @click="emit('edit')" /></span>
</template>
