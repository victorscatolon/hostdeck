/**
 * Text of an open note, shared by every pane that shows it: one load, one autosave and one
 * revision per note.
 */
import type { Ref, ShallowRef } from "vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";

export type NoteDocStatus = "loading" | "saved" | "dirty" | "saving" | "conflict" | "error";
export interface NoteDocHandle {
  readonly id: string;
  readonly meta: Readonly<ShallowRef<NoteMeta | null>>;
  /** Current text, with the edits not saved yet. */
  readonly body: Readonly<Ref<string>>;
  readonly status: Readonly<Ref<NoteDocStatus>>;
  readonly error: Readonly<ShallowRef<AppError | null>>;
  /** Edit made by `origin` (any object that identifies the view). Schedules the save. */
  set(body: string, origin: object): void;
  /** Text changed outside `origin`: another pane, the sync, a rename. Returns the unsubscriber. */
  onChange(origin: object, apply: (body: string) => void): () => void;
  /** Saves now. `false` if it could not. */
  flush(): Promise<boolean>;
  /** Both sides changed the same lines: keeps ours or takes what is saved. */
  resolve(keep: "mine" | "theirs"): Promise<void>;
  /** The saved text, during a conflict. */
  readonly theirs: Readonly<Ref<string | null>>;
  reload(): Promise<void>;
  /** Call on unmounting. The last one flushes and forgets the document. */
  release(): void;
}

export function openNoteDoc(id: string): NoteDocHandle {
  throw new Error(`not implemented: ${id}`);
}
/** Saves everything pending: before locking, exporting, renaming or closing the window. */
export const flushNoteDocs = (): Promise<boolean> => Promise.resolve(true);
