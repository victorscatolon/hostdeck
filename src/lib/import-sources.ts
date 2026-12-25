import { Braces, Database, FileKey, FileTerminal, FolderSync, KeySquare, LayoutDashboard, NotebookText, ShieldCheck } from "@lucide/vue";
import type { Component } from "vue";
import type { ImportSource } from "@/ipc/bindings/ImportSource";

/** What is brought. Also the order and the titles in the dialog. */
export const IMPORT_AREAS = ["hosts", "databases", "apis", "dashboards", "notes", "credentials"] as const;
export type ImportArea = (typeof IMPORT_AREAS)[number];
export type ImportId = ImportSource | "sshConfig" | "apiFiles" | "dashboardFile" | "obsidian";

/**
 * Everything that can be imported. The buttons only say "Import": a new source is a line here, its texts
 * in `import.<id>` and its step in `ImportHub.vue`.
 */
export const IMPORT_SOURCES: { id: ImportId; area: ImportArea; icon: Component }[] = [
  { id: "sshConfig", area: "hosts", icon: FileTerminal },
  { id: "winscp", area: "hosts", icon: FolderSync },
  { id: "dbeaver", area: "databases", icon: Database },
  { id: "apiFiles", area: "apis", icon: Braces },
  { id: "dashboardFile", area: "dashboards", icon: LayoutDashboard },
  { id: "obsidian", area: "notes", icon: NotebookText },
  { id: "dotenv", area: "credentials", icon: FileKey },
  { id: "bitwarden", area: "credentials", icon: ShieldCheck },
  { id: "onepassword", area: "credentials", icon: KeySquare },
];

/** Sources of the areas, or all of them, by area and without the empty ones. */
export const importGroups = (areas: readonly ImportArea[] = IMPORT_AREAS) =>
  IMPORT_AREAS.filter((a) => areas.includes(a)).map((area) => ({ area, sources: IMPORT_SOURCES.filter((s) => s.area === area) }));
