<script setup lang="ts">
import { isTouch } from "@/lib/platform";
import { ArrowDown, ArrowUp, Bookmark, BookmarkMinus, FileText, Folder, Search } from "@lucide/vue";
import { computed, ref, shallowRef } from "vue";
import { useI18n } from "vue-i18n";
import IconButton from "@/components/ui/IconButton.vue";
import type { MenuItem } from "@/components/ui/types";
import UiContextMenu from "@/components/ui/UiContextMenu.vue";
import UiEmpty from "@/components/ui/UiEmpty.vue";
import type { NoteBookmark } from "@/ipc/bindings/NoteBookmark";
import type { Notebook } from "@/ipc/bindings/Notebook";
import { folderPath, openNote, revealInTree, searchNotes } from "@/lib/notes/actions";
import { vTip } from "@/lib/tooltip";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";

const props = defineProps<{ notebook: Notebook }>();
const notes = useNotes();
const ui = useUi();
const { t } = useI18n();
const box = ref<HTMLElement | null>(null);

/** Order while dragging, before it is saved. */
const moving = shallowRef<NoteBookmark[] | null>(null);
const dragged = ref(-1);
const list = computed(() =>
  (moving.value ?? props.notebook.bookmarks).map((b) => {
    if (b.type === "search") return { b, icon: Search, label: b.query, found: true };
    if (b.type === "folder") return { b, icon: Folder, label: folderPath(b.id) || t("notes.shell.missing"), found: notes.folderById.has(b.id) };
    const note = notes.noteById.get(b.id);
    const name = b.title ?? (note && note.name + (b.subpath ? ` ${b.subpath}` : ""));
    return { b, icon: FileText, label: name ?? t("notes.shell.missing"), found: !!note && note.trashedAt === null };
  }),
);
const save = (bookmarks: NoteBookmark[]) => notes.saveNotebook({ ...props.notebook, bookmarks }).catch(ui.fail);
const remove = (i: number) => void save(props.notebook.bookmarks.filter((_, n) => n !== i));
function shift(from: number, to: number) {
  const next = [...props.notebook.bookmarks];
  if (to < 0 || to >= next.length) return;
  next.splice(to, 0, ...next.splice(from, 1));
  void save(next);
}
function open(b: NoteBookmark, e?: MouseEvent) {
  if (b.type === "search") searchNotes(b.query);
  else if (b.type === "folder") revealInTree({ type: "folder", id: b.id });
  else void openNote(b.id, { subpath: b.subpath, newTab: e?.ctrlKey || e?.metaKey });
}
const menuFor = (i: number): MenuItem[] => [
  { label: t("notes.shell.bookmarks.moveUp"), icon: ArrowUp, disabled: i === 0, run: () => shift(i, i - 1) },
  { label: t("notes.shell.bookmarks.moveDown"), icon: ArrowDown, disabled: i === list.value.length - 1, run: () => shift(i, i + 1) },
  { separator: true },
  { label: t("notes.shell.bookmarks.remove"), icon: BookmarkMinus, danger: true, run: () => remove(i) },
];
function startDrag(e: PointerEvent, i: number) {
  if (e.button !== 0 || isTouch(e)) return;
  const y0 = e.clientY;
  let at = i;
  const move = (m: PointerEvent) => {
    if (dragged.value < 0 && Math.abs(m.clientY - y0) < 6) return;
    moving.value ??= [...props.notebook.bookmarks];
    dragged.value = at;
    const over = [...(box.value?.children ?? [])].findIndex((el) => {
      const r = el.getBoundingClientRect();
      return m.clientY >= r.top && m.clientY < r.bottom;
    });
    if (over < 0 || over === at) return;
    const next = [...moving.value];
    next.splice(over, 0, ...next.splice(at, 1));
    moving.value = next;
    dragged.value = at = over;
  };
  const end = (u: Event) => {
    removeEventListener("pointermove", move);
    removeEventListener("pointerup", end);
    removeEventListener("pointercancel", end);
    const next = moving.value;
    dragged.value = -1;
    if (next && u.type === "pointerup" && at !== i) void save(next).finally(() => (moving.value = null));
    else moving.value = null;
  };
  addEventListener("pointermove", move);
  addEventListener("pointerup", end);
  addEventListener("pointercancel", end);
}
/** A drag ends with a click on the same row, which must not open it. */
let wasDragged = false;
function onClick(e: MouseEvent, b: NoteBookmark) {
  if (wasDragged) return;
  open(b, e);
}
const noteDrag = () => {
  wasDragged = dragged.value >= 0;
};
</script>
<template>
  <div class="min-h-0 flex-1 overflow-y-auto px-1.5 pb-4" @pointerup.capture="noteDrag" @pointerdown.capture="wasDragged = false">
    <UiEmpty v-if="!list.length" small :icon="Bookmark" :title="t('notes.shell.bookmarks.empty')" :body="t('notes.shell.bookmarks.emptyBody')" />
    <ul v-else ref="box" :aria-label="t('notes.shell.bookmarks.label')">
      <li v-for="(x, i) in list" :key="i">
        <UiContextMenu :items="menuFor(i)">
          <div class="group/mark flex h-[26px] items-center rounded-sm hover:bg-hover" :class="dragged === i && 'opacity-60'" @pointerdown="startDrag($event, i)">
            <button
              v-tip="{ text: x.label, side: 'right' }"
              type="button"
              class="flex h-full min-w-0 flex-1 items-center gap-1.5 px-1.5 text-left focus-visible:-outline-offset-2"
              :class="!x.found && 'text-faint'"
              :disabled="!x.found"
              @click="onClick($event, x.b)"
              @keydown.alt.up.prevent="shift(i, i - 1)"
              @keydown.alt.down.prevent="shift(i, i + 1)"
              @keydown.delete="remove(i)"
            >
              <component :is="x.icon" :size="14" :stroke-width="1.75" class="shrink-0 text-faint" aria-hidden="true" />
              <span class="truncate">{{ x.label }}</span>
            </button>
            <IconButton class="size-[22px]! opacity-0 focus-visible:opacity-100 group-hover/mark:opacity-100" :icon="BookmarkMinus" :size="13" :label="t('notes.shell.bookmarks.remove')" @pointerdown.stop @click="remove(i)" />
          </div>
        </UiContextMenu>
      </li>
    </ul>
  </div>
</template>
