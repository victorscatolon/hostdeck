<script setup lang="ts">
import { Bookmark, Check, ChevronsUpDown, FileInput, Files, FolderOutput, Hash, NotebookText, Plus, Search, Settings, Trash2 } from "@lucide/vue";
import { computed, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { compact } from "@/lib/platform";
import { displayCombo } from "@/lib/combo";
import { tagColor } from "@/lib/defaults";
import { activeNote, deleteNotebook, newNotebook } from "@/lib/notes/actions";
import { vTip } from "@/lib/tooltip";
import { useKeymap } from "@/stores/keymap";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";
import type { MenuItem } from "../ui/types";
import UiEmpty from "../ui/UiEmpty.vue";
import UiMenu from "../ui/UiMenu.vue";
import BookmarksPanel from "./sidebar/BookmarksPanel.vue";
import FilesPanel from "./sidebar/FilesPanel.vue";
import SearchPanel from "./sidebar/SearchPanel.vue";
import TagsPanel from "./sidebar/TagsPanel.vue";
import TrashPanel from "./sidebar/TrashPanel.vue";

const notes = useNotes();
const ui = useUi();
const keymap = useKeymap();
const { t } = useI18n();

const sorted = computed(() => [...notes.notebooks].sort((a, b) => a.sort - b.sort || a.name.localeCompare(b.name)));
const bookItems = computed<MenuItem[]>(() => {
  const now = notes.current;
  return [
    ...sorted.value.map((n) => ({ label: n.name, icon: n.id === now?.id ? Check : undefined, checked: n.id === now?.id, run: () => notes.select(n.id) })),
    { separator: true },
    { label: t("notes.shell.notebook.new"), icon: Plus, run: () => void newNotebook() },
    { label: t("import.action"), icon: FileInput, run: () => ui.open("import", { areas: ["notes"] }) },
    ...(now
      ? [
          { label: t("notes.shell.notebook.export"), icon: FolderOutput, run: () => ui.open("notesExport", { notebookId: now.id }) },
          { separator: true },
          { label: t("notes.shell.notebook.settings"), icon: Settings, run: () => ui.open("notebook", { value: now }) },
          { label: t("notes.shell.notebook.delete"), icon: Trash2, danger: true, run: () => void deleteNotebook(now) },
        ]
      : []),
  ];
});
const TABS = [
  { id: "files", icon: Files, panel: FilesPanel },
  { id: "search", icon: Search, panel: SearchPanel },
  { id: "tags", icon: Hash, panel: TagsPanel },
  { id: "bookmarks", icon: Bookmark, panel: BookmarksPanel },
  { id: "trash", icon: Trash2, panel: TrashPanel },
] as const;
const panel = computed(() => TABS.find((x) => x.id === notes.tab)?.panel ?? FilesPanel);
const strip = ref<HTMLElement | null>(null);
function step(by: number) {
  const at = TABS.findIndex((x) => x.id === notes.tab);
  notes.tab = TABS[(at + by + TABS.length) % TABS.length].id;
  requestAnimationFrame(() => strip.value?.querySelector<HTMLElement>('[aria-selected="true"]')?.focus());
}
// The side bar goes to the notebook of the note that was opened.
watch(() => activeNote()?.notebookId, (id) => id && id !== notes.current?.id && notes.select(id));

const MIN = 190;
const MAX = 460;
const WIDTH = "ui.sidebarWidth";
const clamp = (px: number) => Math.min(MAX, Math.max(MIN, px));
const width = ref(clamp(Number(localStorage.getItem(WIDTH)) || 244));
function setWidth(px: number) {
  width.value = clamp(px);
  localStorage.setItem(WIDTH, String(width.value));
}
function startResize(e: PointerEvent) {
  const el = e.currentTarget as HTMLElement;
  el.setPointerCapture(e.pointerId);
  const from = e.clientX - width.value;
  const move = (m: PointerEvent) => setWidth(m.clientX - from);
  el.addEventListener("pointermove", move);
  el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
}
</script>
<template>
  <aside class="relative flex min-h-0 flex-col border-r border-line bg-panel" :style="{ width: compact ? 'auto' : `${width}px` }" :aria-label="t('notes.shell.title')">
    <UiEmpty v-if="notes.loaded && !notes.current" fill class="px-4!" :icon="NotebookText" :title="t('notes.shell.notebook.emptyTitle')" :body="t('notes.shell.notebook.emptyBody')">
      <button type="button" class="btn btn-primary" @click="newNotebook()"><Plus :size="14" aria-hidden="true" />{{ t("notes.shell.notebook.new") }}</button>
      <button type="button" class="btn" @click="ui.open('import', { areas: ['notes'] })"><FileInput :size="14" aria-hidden="true" />{{ t("import.action") }}</button>
    </UiEmpty>
    <template v-else-if="notes.current">
      <div class="p-2 pb-1">
        <UiMenu :items="bookItems">
          <button type="button" class="btn btn-quiet w-full justify-start! px-2!" :aria-label="`${t('notes.shell.notebook.label')}: ${notes.current.name}`">
            <NotebookText :size="15" :stroke-width="1.75" class="shrink-0" :style="{ color: tagColor(notes.current.color) ?? 'var(--muted)' }" aria-hidden="true" />
            <span class="min-w-0 flex-1 truncate text-left font-semibold">{{ notes.current.name }}</span>
            <ChevronsUpDown :size="13" class="shrink-0 text-faint" aria-hidden="true" />
          </button>
        </UiMenu>
      </div>
      <div ref="strip" role="tablist" class="mb-1.5 flex border-b border-line px-1.5" :aria-label="t('notes.shell.title')" @keydown.right.prevent="step(1)" @keydown.left.prevent="step(-1)">
        <button
          v-for="x in TABS"
          :key="x.id"
          v-tip="{ text: t(`notes.shell.tab.${x.id}`), combo: x.id === 'search' ? displayCombo(keymap.combos.searchNotes) : undefined }"
          type="button"
          role="tab"
          :aria-selected="notes.tab === x.id"
          :tabindex="notes.tab === x.id ? 0 : -1"
          :aria-label="t(`notes.shell.tab.${x.id}`)"
          class="-mb-px grid h-7 flex-1 place-items-center border-b-2 focus-visible:-outline-offset-2"
          :class="notes.tab === x.id ? 'border-accent text-text' : 'border-transparent text-muted hover:text-text'"
          @click="notes.tab = x.id"
        >
          <component :is="x.icon" :size="15" :stroke-width="1.75" aria-hidden="true" />
        </button>
      </div>
      <component :is="panel" :key="`${notes.current.id}:${notes.tab}`" :notebook="notes.current" />
    </template>
    <div
      v-if="!compact"
      role="separator"
      tabindex="0"
      aria-orientation="vertical"
      :aria-label="t('sidebar.resize')"
      :aria-valuenow="width"
      :aria-valuemin="MIN"
      :aria-valuemax="MAX"
      class="absolute inset-y-0 -right-[3px] z-10 w-[6px] cursor-col-resize hover:bg-accent/40 focus-visible:bg-accent/40"
      @pointerdown.prevent="startResize"
      @keydown.left.prevent="setWidth(width - 12)"
      @keydown.right.prevent="setWidth(width + 12)"
    />
  </aside>
</template>
