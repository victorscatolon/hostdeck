import { onScopeDispose, shallowRef, watch } from "vue";
import type { AppError } from "@/ipc/bindings/AppError";
import { noteGet } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { useNotes } from "@/stores/notes";

/** Saved text of a note for a card, which follows its changes. `body` is `null` while loading. */
export function useNotePreview(noteId: () => string | null) {
  const notes = useNotes();
  const body = shallowRef<string | null>(null);
  const error = shallowRef<AppError | null>(null);
  let turn = 0;
  async function load(id: string | null) {
    const mine = ++turn;
    if (!id) return void (body.value = null);
    try {
      const doc = await noteGet(id);
      if (mine !== turn) return;
      body.value = doc.body;
      error.value = null;
    } catch (e) {
      if (mine === turn) error.value = toAppError(e);
    }
  }
  // `changes` does not say which note changed; reading again is a copy in memory.
  watch([noteId, () => notes.changes], ([id]) => void load(id), { immediate: true });
  onScopeDispose(() => turn++);
  return { body, error };
}
