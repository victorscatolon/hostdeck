import type { ComposerTranslation } from "vue-i18n";

const KINDS = ["notes", "canvases", "bases", "files", "folders"] as const;

/** `3 notes, 1 folder`, without what is zero. */
export function countList(t: ComposerTranslation, counts: Partial<Record<(typeof KINDS)[number], number>>): string {
  const parts = KINDS.flatMap((kind) => {
    const n = counts[kind];
    return n ? [t(`notes.transfer.${kind}`, { n }, n)] : [];
  });
  return parts.join(", ") || t("notes.transfer.nothing");
}

/** Valid on every system, to suggest it. The core checks the names inside. */
export const folderName = (name: string) => name.replace(/[<>:"/\\|?*\p{Cc}]/gu, "_").replace(/^[. ]+|[. ]+$/g, "");

export const joinPath = (parent: string, name: string) => {
  const separator = /^[A-Za-z]:|^\\\\/.test(parent) ? "\\" : "/";
  return parent.replace(/[\\/]+$/, "") + separator + name;
};
