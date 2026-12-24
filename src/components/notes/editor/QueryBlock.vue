<script setup lang="ts">
import { ref, shallowRef, watch } from "vue";
import UiSpinner from "@/components/ui/UiSpinner.vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { NoteMatches } from "@/ipc/bindings/NoteMatches";
import { notesSearch } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { useNoteContext } from "@/lib/notes/markdown/context";
import { splitOf } from "@/lib/notes/markdown/open";
import { useNotes } from "@/stores/notes";

/** ```query: results of a search, always up to date. */
const props = defineProps<{ query: string }>();
const LIMIT = 100;
const { notebookId } = useNoteContext();
const notes = useNotes();
const results = shallowRef<NoteMatches[]>([]);
const error = shallowRef<AppError | null>(null);
const loading = ref(true);
let turn = 0;
watch(
  () => [props.query, notes.changes],
  async () => {
    const mine = ++turn;
    try {
      const found = props.query ? await notesSearch(notebookId, props.query, LIMIT) : [];
      if (mine !== turn) return;
      results.value = found;
      error.value = null;
    } catch (e) {
      if (mine === turn) error.value = toAppError(e);
    }
    if (mine === turn) loading.value = false;
  },
  { immediate: true },
);
/** Text of a match cut where it is highlighted. */
function parts(text: string, ranges: [number, number][]) {
  const out: { text: string; hit: boolean }[] = [];
  let at = 0;
  for (const [from, to] of ranges) {
    if (from < at) continue;
    out.push({ text: text.slice(at, from), hit: false }, { text: text.slice(from, to), hit: true });
    at = to;
  }
  return [...out, { text: text.slice(at), hit: false }].filter((p) => p.text);
}
async function open(e: Event, id: string, line?: number) {
  const { openNote } = await import("@/lib/notes/actions");
  await openNote(id, { split: splitOf(e), line });
}
</script>
<template>
  <div class="md-query">
    <p class="md-query-head"><span class="min-w-0 flex-1 truncate font-mono">{{ query }}</span><span v-if="!loading && !error" class="text-muted">{{ $t("notes.editor.results", { n: results.length }, results.length) }}</span></p>
    <p v-if="loading" class="px-3 py-2" role="status"><UiSpinner /></p>
    <p v-else-if="error" class="px-3 py-2 text-danger">{{ $t(`errors.${error.code}.title`) }} {{ error.message }}</p>
    <ul v-else class="max-h-80 overflow-y-auto">
      <li v-for="r in results" :key="r.noteId">
        <button type="button" class="md-query-note" @click="open($event, r.noteId)">{{ notes.noteById.get(r.noteId)?.path }}</button>
        <button v-for="m in r.matches.slice(0, 3)" :key="m.line" type="button" class="md-query-line" @click="open($event, r.noteId, m.line)"><component :is="p.hit ? 'mark' : 'span'" v-for="(p, i) in parts(m.text, m.ranges)" :key="i">{{ p.text }}</component></button>
      </li>
    </ul>
  </div>
</template>
