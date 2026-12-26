import { t } from "@/i18n";
import type { BoardAccount } from "@/ipc/bindings/BoardAccount";
import type { BoardLink } from "@/ipc/bindings/BoardLink";
import type { BoardTool } from "@/ipc/bindings/BoardTool";
import { useEntities } from "@/stores/entities";
import { useTabs } from "@/stores/tabs";
import { useUi } from "@/stores/ui";

export const TOOLS: BoardTool[] = ["jira", "azureDevops", "trello"];
/** Names of products, the same in every language. */
export const TOOL_NAMES: Record<BoardTool, string> = { jira: "Jira", azureDevops: "Azure DevOps", trello: "Trello" };

export const newAccount = (tool: BoardTool = "jira"): BoardAccount => ({ id: "", name: "", tool, url: "", username: "", secretId: null, apiKey: "", expiresAt: null, color: null, quiet: false, sort: 0 });
export const newLink = (accountId: string, boardId: string, name: string): BoardLink => ({ id: "", accountId, boardId, name, color: null, favorite: false, sort: 0, lastSprintId: null, lastProjectId: null, lastTypeId: null });

/** Address without the path of the page it was copied from. `null` when it is not an address of the tool. */
export function tidyUrl(tool: BoardTool, typed: string): string | null {
  if (tool === "trello") return "";
  const text = typed.trim();
  if (!text) return null;
  let url: URL;
  try {
    url = new URL(/^[a-z]+:\/\//i.test(text) ? text : `https://${text}`);
  } catch {
    return null;
  }
  if (url.protocol !== "https:" || url.username || url.password || !url.hostname.includes(".")) return null;
  const path = url.pathname.split("/").filter(Boolean);
  if (tool === "jira") {
    // Tokens with scopes use this address, where the site is part of the path.
    return url.hostname === "api.atlassian.com" ? (path[0] === "ex" && path[1] === "jira" && path[2] ? `${url.origin}/ex/jira/${path[2]}` : null) : url.origin;
  }
  if (url.hostname.endsWith(".visualstudio.com")) return `https://dev.azure.com/${url.hostname.split(".")[0]}`;
  return url.hostname === "dev.azure.com" && path[0] ? `${url.origin}/${path[0]}` : null;
}

/** Page where the user finds an API key of their own. */
export const TRELLO_KEY_PAGE = "https://trello.com/power-ups/admin";
/** Page where the token is created. `null` while something typed is missing. `key` is the one of Trello. */
export function tokenPage(tool: BoardTool, url: string, key = ""): string | null {
  if (tool === "jira") return "https://id.atlassian.com/manage-profile/security/api-tokens";
  if (tool === "trello") {
    const query = new URLSearchParams({ key, name: "Hostdeck", scope: "read,write", expiration: "never", response_type: "token" });
    return key ? `https://trello.com/1/authorize?${query}` : null;
  }
  const base = tidyUrl(tool, url);
  return tool === "azureDevops" && base ? `${base}/_usersSettings/tokens` : null;
}

export const openBoard = (linkId: string) => useTabs().open({ kind: "board", linkId });

export async function deleteAccount(account: BoardAccount) {
  const entities = useEntities();
  const items = entities.lists.boardLink.filter((l) => l.accountId === account.id).map((l) => l.name);
  const ok = await useUi().confirm({ title: t("boards.account.deleteTitle", { name: account.name }), body: t("boards.account.deleteBody"), items, confirmLabel: t("common.delete"), danger: true });
  if (!ok) return;
  await entities.remove("boardAccount", account.id);
  await entities.reloadKinds(["boardLink"]);
}
