/** What the renderer and its components need to know about the note they are in. */
import { inject, provide, type InjectionKey } from "vue";
import type { LinkResolver } from "./resolver";

export interface NoteContext {
  readonly notebookId: string;
  /** Links are resolved from here; `null` in text that belongs to no note. */
  readonly noteId: string | null;
  readonly links: LinkResolver;
  /** Notes being shown around this one: an embed never opens one of them again. */
  readonly trail: readonly string[];
  readonly compact: boolean;
  /** Toggles the task whose marker starts at this position. Without it, the boxes are read-only. */
  readonly toggleTask?: (at: number, done: boolean) => void;
  /** Goes to a heading or block of the note itself. */
  readonly goTo?: (subpath: string) => void;
}
const KEY: InjectionKey<NoteContext> = Symbol("note");
export const provideNote = (context: NoteContext) => provide(KEY, context);
export function useNoteContext(): NoteContext {
  const context = inject(KEY);
  if (!context) throw new Error("used outside a note");
  return context;
}
/** An embed inside an embed and so on; deeper than this it becomes a link. */
export const MAX_DEPTH = 5;
