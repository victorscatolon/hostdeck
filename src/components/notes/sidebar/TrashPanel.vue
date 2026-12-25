<script setup lang="ts">
import { FileText, Paperclip, Trash2, Undo2 } from "@lucide/vue";
import { computed, ref } from "vue";
import IconButton from "@/components/ui/IconButton.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import type { Notebook } from "@/ipc/bindings/Notebook";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import { formatDate } from "@/lib/format";
import { purgeItems, restoreItems } from "@/lib/notes/actions";
import { vTip } from "@/lib/tooltip";
import { useNotes } from "@/stores/notes";
import { useVirtualRows } from "./virtual";

const props = defineProps<{ notebook: Notebook }>();
const notes = useNotes();
const HEIGHT = 40;
const items = computed(() => {
  const tree = notes.trees.get(props.notebook.id);
  const of = (type: NoteItemRef["type"], list: { id: string; name: string; trashedAt: number | null }[]) =>
    list.flatMap((x) => (x.trashedAt === null ? [] : [{ ref: { type, id: x.id }, name: x.name, at: x.trashedAt }]));
  return tree ? [...of("note", tree.notes), ...of("file", tree.files)].sort((a, b) => b.at - a.at) : [];
});
const box = ref<HTMLElement | null>(null);
const { start, end, total, onScroll } = useVirtualRows(box, () => items.value.length, HEIGHT);
</script>
<template>
  <div class="flex min-h-0 flex-1 flex-col">
    <div v-if="items.length" class="px-2 pb-1"><button type="button" class="btn btn-quiet text-danger!" @click="purgeItems(items.map((x) => x.ref))"><Trash2 :size="14" aria-hidden="true" />{{ $t("notes.shell.trash.emptyAll") }}</button></div>
    <div ref="box" class="min-h-0 flex-1 overflow-y-auto px-1.5 pb-4" @scroll.passive="onScroll">
      <UiEmpty v-if="!items.length" small :icon="Trash2" :title="$t('notes.shell.trash.empty')" />
      <ul class="relative" :style="{ height: `${total}px` }" :aria-label="$t('notes.shell.trash.label')">
        <li v-for="(x, i) in items.slice(start, end)" :key="x.ref.id" class="absolute inset-x-0 flex h-10 items-center gap-1.5 rounded-sm px-1.5 hover:bg-hover" :style="{ top: `${(start + i) * HEIGHT}px` }">
          <component :is="x.ref.type === 'note' ? FileText : Paperclip" :size="14" :stroke-width="1.75" class="shrink-0 text-faint" aria-hidden="true" />
          <div class="min-w-0 flex-1">
            <p v-tip="{ text: x.name, side: 'right' }" class="truncate">{{ x.name }}</p>
            <p class="truncate text-2xs text-faint">{{ $t("notes.shell.trash.at", { date: formatDate(x.at) }) }}</p>
          </div>
          <IconButton :icon="Undo2" :size="14" :label="$t('notes.shell.trash.restore')" @click="restoreItems([x.ref])" />
          <IconButton :icon="Trash2" :size="14" :label="$t('notes.shell.trash.purge')" @click="purgeItems([x.ref], x.name)" />
        </li>
      </ul>
    </div>
  </div>
</template>
