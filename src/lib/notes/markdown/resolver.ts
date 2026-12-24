/** Destinations of the links of a note, asked to the core in batches and kept while something shows them. */
import { getCurrentScope, onScopeDispose, shallowReactive, watch } from "vue";
import type { NoteTarget } from "@/ipc/bindings/NoteTarget";
import { notesResolve } from "@/ipc/commands";
import { useNotes } from "@/stores/notes";
import { onNotesLock } from "../lock";

export interface LinkResolver {
  /** `undefined` until the core answers; `null` when the destination does not exist. Reactive. */
  get(target: string): NoteTarget | null | undefined;
  /** Runs after the answers change. Returns the unsubscriber. */
  onUpdate(run: () => void): () => void;
}
class Resolver implements LinkResolver {
  refs = 0;
  private readonly found = shallowReactive(new Map<string, NoteTarget | null>());
  private readonly wanted = new Set<string>();
  private readonly listeners = new Set<() => void>();
  private queued = false;
  constructor(
    private readonly notebookId: string,
    private readonly from: string | null,
  ) {}
  get(target: string) {
    if (!this.found.has(target) && !this.wanted.has(target)) {
      this.wanted.add(target);
      this.schedule();
    }
    return this.found.get(target);
  }
  onUpdate(run: () => void) {
    this.listeners.add(run);
    return () => this.listeners.delete(run);
  }
  forget() {
    this.found.clear();
    this.wanted.clear();
  }
  refresh() {
    for (const target of this.found.keys()) this.wanted.add(target);
    this.schedule();
  }
  private schedule() {
    if (this.queued || !this.wanted.size) return;
    this.queued = true;
    queueMicrotask(() => void this.ask());
  }
  private async ask() {
    this.queued = false;
    const targets = [...this.wanted];
    try {
      const answers = await notesResolve(this.notebookId, this.from, targets);
      let changed = false;
      targets.forEach((t, i) => {
        // Forgotten while the answer was on its way.
        if (!this.wanted.has(t)) return;
        this.wanted.delete(t);
        const answer = answers[i] ?? null;
        if (this.found.has(t) && JSON.stringify(this.found.get(t)) === JSON.stringify(answer)) return;
        this.found.set(t, answer);
        changed = true;
      });
      if (changed) for (const run of this.listeners) run();
    } catch {
      // Vault locked or notebook deleted: the links stay as they are until the next change.
      for (const t of targets) this.wanted.delete(t);
    }
  }
}

const live = new Map<string, Resolver>();
onNotesLock(() => live.forEach((r) => r.forget()));

/** Must be called in a `setup` or in an effect scope. */
export function useLinkResolver(notebookId: string, from: string | null): LinkResolver {
  const key = `${notebookId} ${from ?? ""}`;
  let resolver = live.get(key);
  if (!resolver) live.set(key, (resolver = new Resolver(notebookId, from)));
  const mine = resolver;
  mine.refs++;
  const notes = useNotes();
  let timer: ReturnType<typeof setTimeout> | undefined;
  watch(
    () => notes.changes,
    () => {
      clearTimeout(timer);
      timer = setTimeout(() => mine.refresh(), 150);
    },
  );
  if (getCurrentScope())
    onScopeDispose(() => {
      clearTimeout(timer);
      if (--mine.refs === 0) live.delete(key);
    });
  return mine;
}
