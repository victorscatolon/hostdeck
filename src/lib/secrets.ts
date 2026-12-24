import { secretDelete, secretSet } from "@/ipc/commands";

/** Secret being edited. The typed value only goes to the core when the form is saved. */
export interface SecretDraft {
  id: string | null;
  value: string;
  removed: boolean;
}
export const secretDraft = (id: string | null): SecretDraft => ({ id, value: "", removed: false });

/**
 * Writes the secrets, then the entity. If the entity fails, deletes the newly created secrets;
 * the removed ones are only deleted once nobody references them any more.
 */
export async function saveWithSecrets<T>(drafts: SecretDraft[], save: (ids: (string | null)[]) => Promise<T>): Promise<T> {
  const created: string[] = [];
  try {
    const ids: (string | null)[] = [];
    for (const d of drafts) {
      if (d.value) {
        const id = await secretSet(d.removed ? null : d.id, d.value);
        if (id !== d.id) created.push(id);
        ids.push(id);
      } else ids.push(d.removed ? null : d.id);
    }
    const saved = await save(ids);
    await Promise.allSettled(drafts.flatMap((d) => (d.removed && d.id ? [secretDelete(d.id)] : [])));
    for (const d of drafts) d.value = "";
    return saved;
  } catch (e) {
    await Promise.allSettled(created.map(secretDelete));
    throw e;
  }
}
