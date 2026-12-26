/** Branch of a card: its name, and the folder of the repository, remembered only on this computer. */
import type { BoardTool } from "@/ipc/bindings/BoardTool";
import type { CardSummary } from "@/ipc/bindings/CardSummary";

const MAX_TITLE = 50;
/** Only plain letters, digits and dashes, whatever the title has. */
export function slug(text: string, max = MAX_TITLE): string {
  const words = text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  let out = "";
  for (const word of words) {
    if (out && out.length + word.length >= max) break;
    out = out ? `${out}-${word}` : word.slice(0, max);
  }
  return out;
}

/** `template` has `{key}`, `{title}` and `{type}`. What a card does not have leaves no loose dash. */
export function branchName(template: string, card: Pick<CardSummary, "key" | "title" | "cardType">): string {
  const values: Record<string, string> = { key: card.key.replace(/[^\p{L}\p{N}_-]+/gu, ""), title: slug(card.title), type: slug(card.cardType?.name ?? "") };
  return template
    .replace(/\{(key|title|type)\}/g, (_, name: string) => values[name])
    .split("/")
    .map((part) => part.trim().replace(/\s+/g, "-").replace(/-{2,}/g, "-").replace(/^[-.]+|[-.]+$/g, ""))
    .filter(Boolean)
    .join("/");
}

/** What usually has a repository of its own. */
export const projectOf = (tool: BoardTool | undefined, boardId: string, card: Pick<CardSummary, "key">) => (tool === "jira" ? card.key.split("-")[0] : boardId.split("/")[0]);

const FOLDERS = "boards.folders";
function folders(): Record<string, string> {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(FOLDERS) ?? "{}");
    return saved && typeof saved === "object" ? (saved as Record<string, string>) : {};
  } catch {
    return {};
  }
}
const keyOf = (accountId: string, project: string) => `${accountId} ${project}`;
export function folderOf(accountId: string, project: string): string | null {
  const found: unknown = folders()[keyOf(accountId, project)];
  return typeof found === "string" ? found : null;
}
export const rememberFolder = (accountId: string, project: string, folder: string) => localStorage.setItem(FOLDERS, JSON.stringify({ ...folders(), [keyOf(accountId, project)]: folder }));
