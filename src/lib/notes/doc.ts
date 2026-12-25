/**
 * Text of an open note, shared by every pane that shows it: one load, one autosave and one
 * revision per note.
 */
import { ref, shallowRef, type Ref, type ShallowRef } from "vue";
import type { AppError } from "@/ipc/bindings/AppError";
import type { NoteDoc } from "@/ipc/bindings/NoteDoc";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import { noteGet, noteSave } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { merge3 } from "./merge";

export type NoteDocStatus = "loading" | "saved" | "dirty" | "saving" | "conflict" | "error";
export interface NoteDocHandle {
  readonly id: string;
  readonly meta: Readonly<ShallowRef<NoteMeta | null>>;
  /** Current text, with the edits not saved yet. */
  readonly body: Readonly<Ref<string>>;
  readonly status: Readonly<Ref<NoteDocStatus>>;
  readonly error: Readonly<ShallowRef<AppError | null>>;
  /** Edit made by `origin` (any object that identifies the view). Schedules the save. Ignored before the text loads. */
  set(body: string, origin: object): void;
  /** Text changed outside `origin`: the load, another pane, the sync, a rename. Returns the unsubscriber. */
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

const IDLE_MS = 1000;
const MAX_WAIT_MS = 5000;
const RETRY_MS = 10_000;

class Doc {
  readonly meta = shallowRef<NoteMeta | null>(null);
  readonly body = ref("");
  readonly status = ref<NoteDocStatus>("loading");
  readonly error = shallowRef<AppError | null>(null);
  readonly theirs = ref<string | null>(null);
  readonly listeners = new Set<{ origin: object; apply: (body: string) => void }>();
  users = 0;
  loaded = false;
  /** Text and revision of the last load or save: the base of the merges. */
  private base = "";
  private revision = "";
  private theirRevision = "";
  private timer: ReturnType<typeof setTimeout> | undefined;
  private dirtySince = 0;
  /** Loads and saves run one at a time. */
  private queue: Promise<unknown> = Promise.resolve();

  constructor(readonly id: string) {}

  get pending() {
    return this.loaded && (this.body.value !== this.base || this.theirs.value !== null);
  }

  private enqueue<T>(job: () => Promise<T>): Promise<T> {
    const next = this.queue.then(job);
    this.queue = next.catch(() => undefined);
    return next;
  }
  private notify(origin?: object) {
    for (const l of [...this.listeners]) if (l.origin !== origin) l.apply(this.body.value);
  }
  private settle() {
    if (this.theirs.value !== null) this.status.value = "conflict";
    else if (this.body.value !== this.base) this.schedule();
    else {
      this.stop();
      this.status.value = "saved";
    }
  }
  private fail(e: unknown) {
    this.error.value = toAppError(e);
    this.status.value = "error";
    // A locked vault is retried on unlocking; a note that no longer exists never saves.
    if (this.pending && !["vaultLocked", "notFound"].includes(this.error.value.code)) this.arm(RETRY_MS);
  }
  private arm(ms: number) {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.save(), ms);
  }
  private schedule() {
    const now = Date.now();
    this.dirtySince ||= now;
    this.status.value = "dirty";
    this.arm(Math.max(0, Math.min(IDLE_MS, this.dirtySince + MAX_WAIT_MS - now)));
  }
  stop() {
    clearTimeout(this.timer);
    this.dirtySince = 0;
  }

  set(body: string, origin: object) {
    if (!this.loaded || body === this.body.value) return;
    this.body.value = body;
    this.notify(origin);
    this.settle();
  }

  /** What is in the vault, merged with what was typed since the last save. */
  private take(got: NoteDoc) {
    this.meta.value = got.meta;
    report(got.meta);
    this.error.value = null;
    if (!this.loaded) {
      this.loaded = true;
      this.base = this.body.value = got.body;
      this.revision = got.revision;
      this.notify();
      return this.settle();
    }
    if (this.theirs.value !== null) {
      this.theirs.value = got.body;
      this.theirRevision = got.revision;
      if (got.body === this.body.value) this.adopt(got.body, got.revision);
      return this.settle();
    }
    if (got.revision === this.revision) return this.settle();
    const merged = merge3(this.base, this.body.value, got.body);
    if (merged === null) {
      this.stop();
      this.theirs.value = got.body;
      this.theirRevision = got.revision;
      return this.settle();
    }
    const changed = merged !== this.body.value;
    this.body.value = merged;
    this.adopt(got.body, got.revision);
    if (changed) this.notify();
    this.settle();
  }
  private adopt(base: string, revision: string) {
    this.base = base;
    this.revision = revision;
    this.theirs.value = null;
  }
  private async fetch() {
    try {
      this.take(await noteGet(this.id));
    } catch (e) {
      this.fail(e);
    }
  }
  pull = () => this.enqueue(() => this.fetch());

  /** One write. `false` when what is on the screen could not be saved. */
  private save = (): Promise<boolean> =>
    this.enqueue(async () => {
      for (let tries = 0; tries < 5; tries++) {
        if (!this.loaded || this.theirs.value !== null) return !this.pending;
        const text = this.body.value;
        if (text === this.base) return true;
        if (locked) return false;
        this.stop();
        this.status.value = "saving";
        try {
          const saved = await noteSave(this.id, text, this.revision);
          this.adopt(text, saved.revision);
          this.error.value = null;
          const { updatedAt } = saved;
          const stamp: NoteStamp = { id: this.id, updatedAt, size: new Blob([text]).size };
          if (this.meta.value) this.meta.value = { ...this.meta.value, ...stamp };
          report(stamp);
          this.settle();
          return true;
        } catch (e) {
          const code = toAppError(e).code;
          if (code !== "remoteChanged") {
            this.fail(e);
            return false;
          }
          await this.fetch();
          if (this.error.value) return false;
        }
      }
      return !this.pending;
    });
  async flush() {
    // What was typed during a write needs another one.
    do {
      if (!(await this.save())) return false;
    } while (this.pending);
    return true;
  }
  /** Back to what is in the vault. */
  discard() {
    if (!this.pending) return;
    const theirs = this.theirs.value;
    if (theirs !== null) this.adopt(theirs, this.theirRevision);
    this.body.value = this.base;
    this.error.value = null;
    this.notify();
    this.settle();
  }
  async resolve(keep: "mine" | "theirs") {
    const theirs = this.theirs.value;
    if (theirs === null) return;
    this.adopt(theirs, this.theirRevision);
    if (keep === "theirs") {
      this.body.value = theirs;
      this.notify();
    }
    this.settle();
    await this.flush();
  }
}

/** What a write changes in the data of a note. */
export type NoteStamp = Pick<NoteMeta, "id" | "updatedAt" | "size">;
let report: (stamp: NoteStamp) => void = () => undefined;
/** The core does not announce a new date or size: the store learns them here. */
export const onNoteStamp = (apply: typeof report) => void (report = apply);

const docs = new Map<string, Doc>();
let locked = false;

/** Text that could not be saved stays in memory, even without a pane, until it can. */
function forget(doc: Doc) {
  if (doc.users || doc.pending || docs.get(doc.id) !== doc) return;
  doc.stop();
  docs.delete(doc.id);
}

export function openNoteDoc(id: string): NoteDocHandle {
  let doc = docs.get(id);
  if (!doc) docs.set(id, (doc = new Doc(id)));
  const d = doc;
  if (!d.loaded || d.error.value) void d.pull();
  d.users++;
  let open = true;
  const mine = new Set<() => void>();
  return {
    id,
    meta: d.meta,
    body: d.body,
    status: d.status,
    error: d.error,
    theirs: d.theirs,
    set: (body, origin) => d.set(body, origin),
    onChange(origin, apply) {
      const entry = { origin, apply };
      d.listeners.add(entry);
      const off = () => {
        d.listeners.delete(entry);
        mine.delete(off);
      };
      mine.add(off);
      return off;
    },
    flush: () => d.flush(),
    resolve: (keep) => d.resolve(keep),
    reload: () => d.pull(),
    release() {
      if (!open) return;
      open = false;
      for (const off of [...mine]) off();
      d.users--;
      void d.flush().finally(() => forget(d));
    },
  };
}

/** Saves everything pending: before locking, exporting, renaming or closing the window. */
export async function flushNoteDocs(): Promise<boolean> {
  const saved = await Promise.all([...docs.values()].filter((d) => d.pending).map((d) => d.flush()));
  return saved.every(Boolean);
}
/** Notes with text that is only in memory. */
export const unsavedNotes = () => [...docs.values()].filter((d) => d.pending).map((d) => ({ id: d.id, name: d.meta.value?.name ?? "" }));

/** Saves one note, if it is open. `false` if it could not. */
export const flushNote = async (id: string) => (await docs.get(id)?.flush()) ?? true;
/** Gives up the text that could not be saved. */
export function discardNote(id: string) {
  const doc = docs.get(id);
  if (!doc) return;
  doc.discard();
  forget(doc);
}

/** Handler of `notes:changed`. `ids` null means everything. Returns the notes that are not open. */
export function noteDocsChanged(ids: readonly string[] | null): string[] {
  for (const d of docs.values()) if (!ids || ids.includes(d.id)) void d.pull();
  return ids?.filter((id) => !docs.has(id)) ?? [];
}
/** A rename or a move changes the data of the note, not its text. */
export function noteMetaChanged(find: (id: string) => NoteMeta | undefined) {
  for (const d of docs.values()) {
    const meta = find(d.id);
    const own = d.meta.value;
    // A list read before the last save has an older date.
    if (meta && own) d.meta.value = own.updatedAt > meta.updatedAt ? { ...meta, updatedAt: own.updatedAt, size: own.size } : meta;
  }
}

/** Forgets every text already saved. What is pending waits for the vault to open again. */
export function lockNoteDocs() {
  locked = true;
  for (const d of [...docs.values()]) {
    d.stop();
    if (!d.pending) docs.delete(d.id);
  }
}
export function unlockNoteDocs() {
  locked = false;
  for (const d of [...docs.values()]) void d.pull().then(() => d.flush()).finally(() => forget(d));
}
