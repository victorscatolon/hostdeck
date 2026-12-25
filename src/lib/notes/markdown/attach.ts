/** Images and files pasted or dropped in a note go to the attachments folder of the notebook. */
import { t } from "@/i18n";
import type { NoteFile } from "@/ipc/bindings/NoteFile";
import type { NoteItemRef } from "@/ipc/bindings/NoteItemRef";
import { noteFileAdd, noteFileAddPath, notesLinkText } from "@/ipc/commands";
import { toAppError } from "@/lib/errors";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";
import { ensureAttachmentsFolder } from "../attachments-folder";
import { formatMoment } from "../dates";
import { mediaKind } from "../canvas/media";

export type Attachable = { file: File } | { path: string; name: string };
const EXTENSION: Record<string, string> = { "image/png": "png", "image/jpeg": "jpg", "image/gif": "gif", "image/webp": "webp", "image/svg+xml": "svg", "image/bmp": "bmp" };

/** The clipboard calls every image `image.png`. */
const nameOf = (file: File) =>
  !file.name || /^image\.\w+$/i.test(file.name) ? `${t("notes.editor.attach.imageName", { date: formatMoment(new Date(), "YYYYMMDDHHmmss") })}.${EXTENSION[file.type] ?? "bin"}` : file.name;

/** Text that shows the item: media and embeds inside the note, the rest as a link. */
export async function linkTo(noteId: string, item: NoteItemRef, embed: boolean): Promise<string> {
  return `${embed ? "!" : ""}[[${await notesLinkText(noteId, item)}]]`;
}
/** Attaches one after the other and returns the text to insert. What fails is reported and skipped. */
export async function attach(notebookId: string, noteId: string, items: readonly Attachable[]): Promise<string[]> {
  const ui = useUi();
  const out: string[] = [];
  const notes = useNotes();
  const notebook = notes.notebooks.find((n) => n.id === notebookId);
  if (!notebook) return out;
  for (const item of items) {
    const name = "file" in item ? nameOf(item.file) : item.name;
    try {
      const folder = await ensureAttachmentsFolder(notebook, notes.noteById.get(noteId));
      const added: NoteFile = "file" in item ? await noteFileAdd(notebookId, folder?.id ?? null, name, new Uint8Array(await item.file.arrayBuffer())) : await noteFileAddPath(notebookId, folder?.id ?? null, item.path);
      out.push(await linkTo(noteId, { type: "file", id: added.id }, mediaKind(added) !== "other"));
    } catch (e) {
      const error = toAppError(e);
      ui.toast("error", t("notes.editor.attach.failed", { name }), t(`errors.${error.code}.action`), error);
    }
  }
  return out;
}
