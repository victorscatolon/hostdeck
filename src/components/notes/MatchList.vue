<script setup lang="ts">
import { ChevronRight } from "@lucide/vue";
import { ref } from "vue";
import type { NoteMatches } from "@/ipc/bindings/NoteMatches";
import { openNote } from "@/lib/notes/actions";
import { useNotes } from "@/stores/notes";
import { pieces } from "./matches";

/** Lines of notes grouped by note. The slot goes next to each line. */
defineProps<{ groups: NoteMatches[]; label: string }>();
const notes = useNotes();
const closed = ref(new Set<string>());
function toggle(id: string) {
  const next = new Set(closed.value);
  if (!next.delete(id)) next.add(id);
  closed.value = next;
}
const beside = (e: MouseEvent) => (e.ctrlKey || e.metaKey ? { newTab: true } : {});
</script>
<template>
  <ul :aria-label="label">
    <li v-for="g in groups" :key="g.noteId" class="mb-1">
      <div class="flex h-[26px] items-center rounded-sm hover:bg-hover">
        <button type="button" class="grid h-full w-5 shrink-0 place-items-center" :aria-expanded="!closed.has(g.noteId)" :aria-label="notes.noteById.get(g.noteId)?.name" @click="toggle(g.noteId)">
          <ChevronRight :size="13" class="text-faint transition-transform" :class="!closed.has(g.noteId) && 'rotate-90'" aria-hidden="true" />
        </button>
        <button type="button" class="flex h-full min-w-0 flex-1 items-center gap-2 pr-1.5 text-left focus-visible:-outline-offset-2" :title="notes.noteById.get(g.noteId)?.path" @click="openNote(g.noteId, beside($event))">
          <span class="min-w-0 flex-1 truncate font-medium">{{ notes.noteById.get(g.noteId)?.name }}</span>
          <span v-if="g.total" class="text-xs tabular-nums text-faint">{{ g.total }}</span>
        </button>
      </div>
      <ul v-if="!closed.has(g.noteId) && g.matches.length" class="ml-[10px] border-l border-line pl-2">
        <li v-for="(m, i) in g.matches" :key="i" class="group/match flex items-start gap-1 rounded-sm hover:bg-hover">
          <button type="button" class="min-w-0 flex-1 px-1.5 py-1 text-left text-xs text-muted [overflow-wrap:anywhere] focus-visible:-outline-offset-2" @click="openNote(g.noteId, { line: m.line, ...beside($event) })">
            <template v-for="(p, n) in pieces(m)" :key="n"><mark v-if="p.hit" class="rounded-[2px] bg-accent-soft font-medium text-text">{{ p.text }}</mark><template v-else>{{ p.text }}</template></template>
          </button>
          <slot :note-id="g.noteId" :match="m" />
        </li>
        <li v-if="g.total > g.matches.length" class="px-1.5 py-0.5 text-xs text-faint">{{ $t("notes.shell.search.moreMatches", { n: g.total - g.matches.length }) }}</li>
      </ul>
    </li>
  </ul>
</template>
