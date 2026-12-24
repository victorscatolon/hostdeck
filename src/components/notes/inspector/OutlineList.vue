<script setup lang="ts">
import { onBeforeUnmount, shallowRef, watch } from "vue";
import { outlineOf, type OutlineItem } from "@/lib/notes/outline";

const props = defineProps<{ body: string }>();
defineEmits<{ go: [line: number] }>();
const items = shallowRef<OutlineItem[]>(outlineOf(props.body));
let timer: ReturnType<typeof setTimeout> | undefined;
watch(() => props.body, (body) => {
  clearTimeout(timer);
  timer = setTimeout(() => (items.value = outlineOf(body)), 250);
});
onBeforeUnmount(() => clearTimeout(timer));
</script>
<template>
  <p v-if="!items.length" class="px-3 py-2 text-muted">{{ $t("notes.shell.inspector.noOutline") }}</p>
  <ul v-else class="px-1.5" :aria-label="$t('notes.shell.inspector.outline')">
    <li v-for="h in items" :key="h.line">
      <button type="button" class="flex min-h-[26px] w-full items-center rounded-sm py-0.5 pr-2 text-left hover:bg-hover focus-visible:-outline-offset-2" :class="h.level === 1 ? 'font-medium' : 'text-muted'" :style="{ paddingLeft: `${6 + (h.level - 1) * 12}px` }" @click="$emit('go', h.line)">
        <span class="min-w-0 truncate" :title="h.text">{{ h.text }}</span>
      </button>
    </li>
  </ul>
</template>
