/** Commands and queries of a note. They only fill a dialog: running is always decided there. */
import { t } from "@/i18n";
import { newSnippet } from "@/lib/defaults";
import { useUi } from "@/stores/ui";

export const runShellBlock = (code: string, from: string) =>
  useUi().open("runSnippet", { snippet: { ...newSnippet(), name: t("notes.editor.runFrom", { name: from }), body: code.trimEnd() }, hostIds: [] });
export const runSqlBlock = (code: string, from: string) => useUi().open("pickDatabase", { sql: { name: from, text: code.trimEnd() } });
