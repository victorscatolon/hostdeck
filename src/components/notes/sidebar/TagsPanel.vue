<script setup lang="ts">
import { ChevronRight, Hash } from "@lucide/vue";
import { computed, nextTick, ref, shallowRef, watch } from "vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import type { Notebook } from "@/ipc/bindings/Notebook";
import type { NoteTag } from "@/ipc/bindings/NoteTag";
import { notesTags } from "@/ipc/commands";
import { includes } from "@/lib/fuzzy";
import { searchNotes } from "@/lib/notes/actions";
import { vTip } from "@/lib/tooltip";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";
import { tagTree, type TagNode } from "./tree";

const props = defineProps<{ notebook: Notebook }>();
const notes = useNotes();
const ui = useUi();
const tags = shallowRef<NoteTag[] | null>(null);
const filter = ref("");
const closed = ref(new Set<string>());
const box = ref<HTMLElement | null>(null);
const focused = ref("");

let run = 0;
async function load() {
  const mine = ++run;
  try {
    const found = await notesTags(props.notebook.id);
    if (mine === run) tags.value = found;
  } catch (e) {
    ui.fail(e);
  }
}
let timer: ReturnType<typeof setTimeout> | undefined;
watch(() => props.notebook.id, load, { immediate: true });
watch(() => notes.changes, () => {
  clearTimeout(timer);
  timer = setTimeout(() => void load(), 400);
});

interface Row {
  tag: TagNode;
  depth: number;
  open: boolean;
  parent: string;
}
const rows = computed(() => {
  const list = (tags.value ?? []).filter((x) => !filter.value.trim() || includes(x.name, filter.value));
  const out: Row[] = [];
  const walk = (nodes: TagNode[], depth: number, parent: string) => {
    for (const tag of nodes) {
      const open = !!filter.value.trim() || !closed.value.has(tag.name);
      out.push({ tag, depth, open, parent });
      if (open) walk(tag.children, depth + 1, tag.name);
    }
  };
  walk(tagTree(list), 0, "");
  return out;
});
const tabStop = computed(() => (rows.value.some((r) => r.tag.name === focused.value) ? focused.value : rows.value[0]?.tag.name));
function toggle(name: string, open = closed.value.has(name)) {
  const next = new Set(closed.value);
  if (open) next.delete(name);
  else next.add(name);
  closed.value = next;
}
async function focusRow(row: Row | undefined) {
  if (!row) return;
  focused.value = row.tag.name;
  await nextTick();
  box.value?.querySelector<HTMLElement>(`[data-tag="${CSS.escape(row.tag.name)}"]`)?.focus();
}
const search = (tag: TagNode) => searchNotes(`tag:#${tag.name}`);
function onKey(e: KeyboardEvent, row: Row) {
  const at = rows.value.indexOf(row);
  const branch = row.tag.children.length > 0;
  const actions: Record<string, () => void> = {
    ArrowDown: () => void focusRow(rows.value[at + 1]),
    ArrowUp: () => void focusRow(rows.value[at - 1]),
    Home: () => void focusRow(rows.value[0]),
    End: () => void focusRow(rows.value.at(-1)),
    ArrowRight: () => (branch && !row.open ? toggle(row.tag.name, true) : void focusRow(branch ? rows.value[at + 1] : undefined)),
    ArrowLeft: () => (branch && row.open ? toggle(row.tag.name, false) : void focusRow(rows.value.find((r) => r.tag.name === row.parent))),
    Enter: () => search(row.tag),
    " ": () => search(row.tag),
  };
  if (!(e.key in actions) || e.ctrlKey || e.metaKey || e.altKey) return;
  e.preventDefault();
  actions[e.key]();
}
</script>
<template>
  <div class="flex min-h-0 flex-1 flex-col">
    <UiEmpty v-if="tags && !tags.length" small :icon="Hash" :title="$t('notes.shell.tags.empty')" :body="$t('notes.shell.tags.emptyBody')" />
    <template v-else>
      <div class="px-2 pb-1"><input v-model="filter" type="text" class="field" :placeholder="$t('notes.shell.tags.filter')" :aria-label="$t('notes.shell.tags.filter')" @keydown.esc="filter = ''" @keydown.down.prevent="focusRow(rows[0])" /></div>
      <div ref="box" role="tree" :aria-label="$t('notes.shell.tags.label')" class="min-h-0 flex-1 overflow-y-auto px-1.5 pb-4">
        <div
          v-for="row in rows"
          :key="row.tag.name"
          role="treeitem"
          :data-tag="row.tag.name"
          :aria-level="row.depth + 1"
          :aria-expanded="row.tag.children.length ? row.open : undefined"
          :tabindex="row.tag.name === tabStop ? 0 : -1"
          class="flex h-[26px] items-center gap-1.5 rounded-sm pr-2 hover:bg-hover focus-visible:-outline-offset-2"
          :style="{ paddingLeft: `${4 + row.depth * 12}px` }"
          @focus="focused = row.tag.name"
          @click="search(row.tag)"
          @keydown="onKey($event, row)"
        >
          <span v-if="row.tag.children.length" class="grid h-full w-4 place-items-center" @click.stop="toggle(row.tag.name)"><ChevronRight :size="13" class="text-faint transition-transform" :class="row.open && 'rotate-90'" aria-hidden="true" /></span>
          <span v-else class="w-4" />
          <Hash :size="13" class="shrink-0 text-faint" aria-hidden="true" />
          <span v-tip="{ text: `#${row.tag.name}`, side: 'right' }" class="min-w-0 flex-1 truncate">{{ row.tag.label }}</span>
          <span class="text-xs tabular-nums text-faint">{{ row.tag.count }}</span>
        </div>
        <p v-if="tags && !rows.length" class="px-2 py-2 text-muted">{{ $t("notes.shell.tags.nothing") }}</p>
      </div>
    </template>
  </div>
</template>
