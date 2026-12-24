import type { NoteFolder } from "@/ipc/bindings/NoteFolder";
import type { Notebook } from "@/ipc/bindings/Notebook";
import type { NoteMeta } from "@/ipc/bindings/NoteMeta";
import { noteFolderEnsure } from "@/ipc/commands";

/**
 * Path of the folder for new attachments. As in Obsidian, `./` and `./sub` are relative to the
 * folder of the note; anything else, to the notebook. Empty is the root.
 */
export function attachmentsPath(setting: string, notePath: string | null): string {
  const parts = setting.trim().split("/");
  const own = parts[0] === "." && notePath ? notePath.split("/").slice(0, -1) : [];
  return [...own, ...parts.filter((p) => p !== "" && p !== ".")].join("/");
}

/** Creates the folder if it is missing. `null` is the root. */
export const ensureAttachmentsFolder = (notebook: Pick<Notebook, "id" | "attachmentsFolder">, note: Pick<NoteMeta, "path"> | null | undefined): Promise<NoteFolder | null> =>
  noteFolderEnsure(notebook.id, attachmentsPath(notebook.attachmentsFolder, note?.path ?? null));
