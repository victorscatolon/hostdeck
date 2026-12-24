/** What must be forgotten when the vault locks. The modules with a cache say so here, so that locking does not load them. */
const forgets = new Set<() => void>();
export const onNotesLock = (forget: () => void) => void forgets.add(forget);
export function forgetNotes() {
  for (const forget of forgets) forget();
}
