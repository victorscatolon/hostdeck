import type { ApiRequest } from "@/ipc/bindings/ApiRequest";

export const looksLikeCurl = (text: string) => /^\s*(?:\$\s*)?curl(?:\.exe)?\s+\S/i.test(text);
/** The request keeps its place and its name; the rest is that of the command. */
export const fillFrom = (request: ApiRequest, parsed: ApiRequest): ApiRequest => ({
  ...parsed,
  id: request.id,
  collectionId: request.collectionId,
  folderId: request.folderId,
  sort: request.sort,
  name: request.name,
  description: request.description,
  scripts: request.scripts,
});
/** Scheme typed in the address that changes the kind of request; `null` leaves it. */
export function kindOfUrl(url: string, kind: ApiRequest["kind"]): ApiRequest["kind"] | null {
  if (kind !== "webSocket" && /^wss?:\/\//i.test(url)) return "webSocket";
  if (kind === "webSocket" && /^https?:\/\//i.test(url)) return "http";
  return null;
}
