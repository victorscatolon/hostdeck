/** `blob:` URLs of the attachments, shared by every view that shows the same content. */
import { computed, effectScope, onScopeDispose, shallowReactive, toValue, watch, type ComputedRef, type MaybeRefOrGetter } from "vue";
import type { AppError } from "@/ipc/bindings/AppError";
import { noteFileRead } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { useNotes } from "@/stores/notes";
import { useVault } from "@/stores/vault";

interface Entry {
  refs: number;
  url: string | null;
  error: AppError | null;
  loading: boolean;
  expiry?: ReturnType<typeof setTimeout>;
}
export interface NoteFileUrl {
  /** `null` while loading, after an error, or with the vault locked. */
  readonly url: ComputedRef<string | null>;
  readonly error: ComputedRef<AppError | null>;
  readonly loading: ComputedRef<boolean>;
  /** The content was not received by the sync yet; it loads by itself when it arrives. */
  readonly pending: ComputedRef<boolean>;
  readonly retry: () => void;
}

/** Views that scroll in and out would read the same file again and again without this delay. */
const KEEP_MS = 10_000;
const cache = new Map<string, Entry>();
let watching = false;

export const isContentPending = (e: AppError | null) => e?.code === "notFound" && e.detail === "contentPending";

/** Only what is shown as media keeps its type: a `blob:` of HTML would run as the app if it were ever opened. */
const safeType = (mime: string) => (/^(image|audio|video)\/[\w.+-]+$/.test(mime) ? mime : "application/octet-stream");

async function read(key: string, entry: Entry, id: string) {
  entry.loading = true;
  entry.error = null;
  try {
    const data = await noteFileRead(id);
    // Locked or forgotten in the meantime: the content must not stay in memory.
    if (cache.get(key) !== entry) return;
    entry.url = URL.createObjectURL(new Blob([data], { type: safeType(useNotes().fileById.get(id)?.mime ?? "") }));
  } catch (e) {
    entry.error = toAppError(e);
  } finally {
    entry.loading = false;
  }
}
function forget(key: string, entry: Entry) {
  clearTimeout(entry.expiry);
  if (entry.url) URL.revokeObjectURL(entry.url);
  entry.url = null;
  if (cache.get(key) === entry) cache.delete(key);
}
/** Revokes every URL. Called when the vault locks. */
export function clearNoteFileUrls() {
  for (const [key, entry] of [...cache]) forget(key, entry);
}

function acquire(key: string, id: string): Entry {
  if (!watching) {
    watching = true;
    // Detached: it outlives the component that happened to be the first.
    effectScope(true).run(() => watch(() => useVault().ready, (ready) => !ready && clearNoteFileUrls(), { flush: "sync" }));
  }
  let entry = cache.get(key);
  if (!entry) {
    entry = shallowReactive<Entry>({ refs: 0, url: null, error: null, loading: false });
    cache.set(key, entry);
    void read(key, entry, id);
  }
  clearTimeout(entry.expiry);
  entry.refs++;
  return entry;
}
function release(key: string, entry: Entry) {
  if (--entry.refs > 0) return;
  // An error is not worth keeping: the next view tries again.
  if (entry.error) forget(key, entry);
  else entry.expiry = setTimeout(() => forget(key, entry), KEEP_MS);
}

/** URL of the attachment for `<img>`, `<audio>` and `<video>`. Must be called in a `setup`. */
export function useNoteFileUrl(fileId: MaybeRefOrGetter<string | null | undefined>): NoteFileUrl {
  const notes = useNotes();
  const vault = useVault();
  const held = shallowReactive<{ key: string; id: string; entry: Entry | null }>({ key: "", id: "", entry: null });
  const drop = () => {
    if (held.entry) release(held.key, held.entry);
    held.entry = null;
  };
  watch(
    () => {
      const id = vault.ready ? toValue(fileId) : null;
      // The content of an id may be replaced; that of a `contentId` never is.
      return id ? `${id} ${notes.fileById.get(id)?.contentId ?? ""}` : "";
    },
    (key) => {
      drop();
      if (!key) return;
      const id = key.slice(0, key.indexOf(" "));
      held.key = key;
      held.id = id;
      held.entry = acquire(key, id);
    },
    { immediate: true },
  );
  onScopeDispose(drop);

  const pending = computed(() => isContentPending(held.entry?.error ?? null));
  const retry = () => {
    const entry = held.entry;
    if (entry?.error && !entry.loading) void read(held.key, entry, held.id);
  };
  watch(() => notes.changes, () => pending.value && retry());
  return {
    url: computed(() => held.entry?.url ?? null),
    error: computed(() => held.entry?.error ?? null),
    loading: computed(() => held.entry?.loading ?? false),
    pending,
    retry,
  };
}
