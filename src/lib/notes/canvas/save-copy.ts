import { save, shownPath } from "@/lib/dialog";
import { t } from "@/i18n";
import type { NoteFile } from "@/ipc/bindings/NoteFile";
import { noteFileExport } from "@/ipc/commands";
import { useUi } from "@/stores/ui";

/** Writes an attachment outside the vault, after saying that the copy is not encrypted. */
export async function saveCopy(file: NoteFile) {
  const ui = useUi();
  try {
    if (!(await ui.confirm({ title: t("notes.canvas.file.saveTitle"), body: t("notes.canvas.file.saveBody"), confirmLabel: t("notes.canvas.file.saveCopy") }))) return;
    const path = await save({ defaultPath: file.name });
    if (!path) return;
    await noteFileExport(file.id, path);
    ui.ok(t("notes.canvas.file.saved"), shownPath(path));
  } catch (e) {
    ui.fail(e);
  }
}
