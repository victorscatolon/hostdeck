/** First request of a block written as in `.http` files. */
import type { ApiLanguage } from "@/ipc/bindings/ApiLanguage";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import { emptyParam } from "../defaults";
import { splitUrl } from "../url";
import { newApiRequest } from "./defaults";

const languageOf = (type: string, body: string): ApiLanguage => {
  if (/json/i.test(type) || (!type && /^\s*[[{]/.test(body))) return "json";
  if (/html/i.test(type)) return "html";
  if (/xml/i.test(type)) return "xml";
  return /javascript/i.test(type) ? "javascript" : "text";
};
/** `null` when there is no address. */
export function parseHttpBlock(code: string): Partial<ApiRequest> | null {
  const lines = code.replace(/\r\n?/g, "\n").split("\n");
  let name = "";
  let at = 0;
  // Comments, separators and definitions of variables come before the request.
  for (; at < lines.length; at++) {
    const line = lines[at].trim();
    const title = /^###\s*(\S.*)$/.exec(line) ?? /^(?:#|\/\/)\s*@name\s+(.+)$/.exec(line);
    if (title) name = title[1].trim();
    else if (line && !/^(#|\/\/|@)/.test(line)) break;
  }
  const first = /^(?:([A-Z][A-Z-]*)\s+)?(\S.*?)(?:\s+HTTP\/[\d.]+)?$/.exec((lines[at] ?? "").trim());
  if (!first) return null;
  let address = first[2];
  // The address may go on in the next lines, starting with ? or &.
  while (/^\s+[?&]/.test(lines[at + 1] ?? "")) address += lines[++at].trim();
  if (/\s/.test(address.replace(/\{\{.*?\}\}/g, ""))) return null;
  if (!/^(\w+:\/\/|\{\{|\/)/.test(address) && !/^[\w-]+(\.[\w-]+)*(:\d+)?([/?].*)?$/.test(address)) return null;

  const headers: ApiRequest["headers"] = [];
  for (at++; at < lines.length; at++) {
    const line = lines[at].trim();
    if (!line || line.startsWith("###")) break;
    if (/^(#|\/\/)/.test(line)) continue;
    const colon = line.indexOf(":");
    if (colon > 0) headers.push(emptyParam(line.slice(0, colon).trim(), line.slice(colon + 1).trim()));
  }
  const rest = lines.slice(at);
  const next = rest.findIndex((l) => l.startsWith("###"));
  const raw = (next < 0 ? rest : rest.slice(0, next)).join("\n").trim();
  const host = headers.find((h) => h.key.toLowerCase() === "host");
  if (address.startsWith("/")) {
    if (!host) return null;
    address = `https://${host.value}${address}`;
  }
  const { url, query } = splitUrl(address);
  const type = headers.find((h) => h.key.toLowerCase() === "content-type")?.value ?? "";
  const { body } = newApiRequest("");
  return {
    name,
    method: first[1] ?? "GET",
    url,
    query: query.map((q) => emptyParam(q.key, q.value)),
    headers: headers.filter((h) => h !== host),
    body: raw ? { ...body, mode: "raw", language: languageOf(type, raw), raw } : body,
  };
}
