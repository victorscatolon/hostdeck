/** Commands, queries and requests of a note. They only fill a dialog or an unsaved request: running is always decided there. */
import { t } from "@/i18n";
import { newRequest } from "@/lib/api/collections/actions";
import { parseHttpBlock } from "@/lib/api/collections/http-block";
import { newSnippet } from "@/lib/defaults";
import { useUi } from "@/stores/ui";
import { onNotesLock } from "../lock";

/** Dialogs live outside the panes: with the text of a note, they close when the vault locks. */
const shown = new WeakSet<object>();
onNotesLock(() => {
  const ui = useUi();
  for (const d of ui.dialogs) if (shown.has(d.props)) ui.close(d.id);
});
const ours = <T extends object>(props: T): T => {
  shown.add(props);
  return props;
};

export const runShellBlock = (code: string, from: string) =>
  useUi().open("runSnippet", ours({ snippet: { ...newSnippet(), name: t("notes.editor.runFrom", { name: from }), body: code.trimEnd() }, hostIds: [] }));
export const runSqlBlock = (code: string, from: string) => useUi().open("pickDatabase", ours({ sql: { name: from, text: code.trimEnd() } }));
export function runHttpBlock(code: string) {
  const request = parseHttpBlock(code);
  if (!request) return useUi().info(t("api.shell.note.invalid"), t("api.shell.note.invalidBody"));
  return newRequest(request);
}
