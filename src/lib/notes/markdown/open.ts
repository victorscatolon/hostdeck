/** What a click on something of a note does. */
import { openUrl } from "@tauri-apps/plugin-opener";
import { t } from "@/i18n";
import { openDatabase, openHost } from "@/lib/actions";
import { isMac } from "@/lib/combo";
import type { SplitDir } from "@/lib/layout";
import { useEntities } from "@/stores/entities";
import { useNotes } from "@/stores/notes";
import { useUi } from "@/stores/ui";
import type { LinkTarget } from "./links";

/** Nothing else leaves the app, whatever the note says. */
export function openExternal(url: string) {
  if (/^(https?:\/\/|mailto:)/i.test(url)) openUrl(url).catch(useUi().fail);
}
export const isMod = (e: { ctrlKey: boolean; metaKey: boolean }) => (isMac ? e.metaKey : e.ctrlKey);
/** With Mod it opens beside. */
export const splitOf = (e: Event): SplitDir | undefined => ("ctrlKey" in e && isMod(e as MouseEvent) ? "row" : undefined);

export function openEntity(kind: "host" | "database", id: string) {
  const entities = useEntities();
  if (kind === "database" && entities.dbById.has(id)) return void openDatabase(id);
  const host = kind === "host" ? entities.hostById.get(id) : undefined;
  if (host) openHost(host);
  else useUi().info(t("notes.editor.entityMissing"));
}
export function searchTag(tag: string) {
  useUi().showSidebar("notes");
  useNotes().search(`tag:#${tag}`);
}
export async function followLink(link: LinkTarget, notebookId: string, noteId: string | null, split?: SplitDir) {
  if (link.type === "external") openExternal(link.url);
  else if (link.type === "entity") openEntity(link.kind, link.id);
  else if (link.type === "note") {
    const { openLink } = await import("@/lib/notes/actions");
    await openLink(notebookId, noteId, link.target, { split });
  } else useUi().info(t("notes.editor.blockedLink", { url: link.url }));
}
