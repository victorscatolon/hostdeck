<script setup lang="ts">
import { Code } from "@lucide/vue";
import { computed } from "vue";
import IconButton from "@/components/ui/IconButton.vue";
import { blockComponent } from "@/lib/notes/markdown/blocks";
/** Formula, diagram, base or search in the live preview. */
const props = defineProps<{ info: string; code: string }>();
const emit = defineEmits<{ edit: [] }>();
const drawn = computed(() => blockComponent(props.info, props.code));
</script>
<template>
  <div class="md md-live-block">
    <component :is="drawn.component" v-if="drawn" v-bind="drawn.props" />
    <IconButton class="md-live-edit size-[24px]!" :icon="Code" :size="14" :label="$t('notes.editor.editSource')" @click="emit('edit')" />
  </div>
</template>
