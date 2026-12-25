/** Header names and values to complete, and those the core adds by itself. */
import type { ApiLanguage } from "@/ipc/bindings/ApiLanguage";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";

export const MIME: Record<ApiLanguage, string> = { text: "text/plain", json: "application/json", xml: "application/xml", html: "text/html", javascript: "application/javascript" };

const TYPES = ["application/json", "application/xml", "application/x-www-form-urlencoded", "multipart/form-data", "text/plain", "text/html", "text/csv", "application/octet-stream", "application/graphql-response+json"];
const CACHE = ["no-cache", "no-store", "max-age=0"];
const VALUES: Record<string, string[]> = {
  "Accept": ["*/*", ...TYPES, "text/event-stream", "image/*"],
  "Accept-Encoding": ["gzip, deflate, br, zstd", "identity"],
  "Accept-Language": ["en-US,en;q=0.9", "pt-BR,pt;q=0.9"],
  "Authorization": ["Bearer ", "Basic "],
  "Cache-Control": CACHE,
  "Connection": ["keep-alive", "close"],
  "Content-Encoding": ["gzip", "br", "deflate"],
  "Content-Language": [],
  "Content-Type": TYPES,
  "Cookie": [],
  "Expect": ["100-continue"],
  "Forwarded": [],
  "Host": [],
  "Idempotency-Key": ["{{$guid}}"],
  "If-Match": ["*"],
  "If-Modified-Since": [],
  "If-None-Match": ["*"],
  "Origin": [],
  "Pragma": ["no-cache"],
  "Prefer": ["return=representation", "return=minimal", "respond-async"],
  "Range": ["bytes=0-1023"],
  "Referer": [],
  "User-Agent": [],
  "X-API-Key": [],
  "X-Correlation-ID": ["{{$guid}}"],
  "X-Forwarded-For": [],
  "X-Forwarded-Host": [],
  "X-Forwarded-Proto": ["https", "http"],
  "X-Request-ID": ["{{$guid}}"],
  "X-Requested-With": ["XMLHttpRequest"],
};
export const HEADER_NAMES = Object.keys(VALUES);
const byLower = new Map(Object.entries(VALUES).map(([k, v]) => [k.toLowerCase(), v]));
export const headerValues = (name: string): string[] => byLower.get(name.trim().toLowerCase()) ?? [];

export function bodyContentType(request: Pick<ApiRequest, "body">): string | null {
  const { mode, language } = request.body;
  if (mode === "raw") return MIME[language];
  if (mode === "urlEncoded") return "application/x-www-form-urlencoded";
  if (mode === "formData") return "multipart/form-data; boundary=…";
  if (mode === "graphql") return "application/json";
  return mode === "file" ? "application/octet-stream" : null;
}

export interface AutoHeader {
  key: string;
  /** Known only when sending, when `null`. */
  value: string | null;
  /** Written by the user, so the automatic one is not sent. */
  replaced: boolean;
}
export function automaticHeaders(request: Pick<ApiRequest, "body" | "headers" | "settings" | "kind">, hasAuth: boolean): AutoHeader[] {
  const own = new Set(request.headers.filter((h) => h.enabled).map((h) => h.key.trim().toLowerCase()));
  const type = request.kind === "http" ? bodyContentType(request) : null;
  const list: [string, string | null][] = [["Host", null], ["User-Agent", null], ["Accept", "*/*"], ["Accept-Encoding", null]];
  if (type) list.push(["Content-Type", type], ["Content-Length", null]);
  if (hasAuth) list.push(["Authorization", null]);
  if (request.settings.cookies !== false) list.push(["Cookie", null]);
  return list.map(([key, value]) => ({ key, value, replaced: own.has(key.toLowerCase()) }));
}
