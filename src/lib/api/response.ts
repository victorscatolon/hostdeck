/** What the response panel works out from the result. */
import type { ApiExample } from "@/ipc/bindings/ApiExample";
import type { ApiLanguage } from "@/ipc/bindings/ApiLanguage";
import type { ApiResponse } from "@/ipc/bindings/ApiResponse";
import type { ApiResult } from "@/ipc/bindings/ApiResult";
import type { ApiTimings } from "@/ipc/bindings/ApiTimings";
import { formatJson, formatXml } from "./format";

/** Statuses with an explanation of their own in the texts; the rest use the one of the class. */
const EXPLAINED = new Set([101, 200, 201, 202, 204, 206, 301, 302, 303, 304, 307, 308, 400, 401, 403, 404, 405, 406, 408, 409, 410, 413, 415, 422, 429, 500, 501, 502, 503, 504]);
export const statusKey = (status: number) => (EXPLAINED.has(status) ? `s${status}` : `c${Math.min(5, Math.max(1, Math.floor(status / 100)))}`);
export const statusTone = (status: number): "ok" | "plain" | "error" => (status >= 400 || status < 100 ? "error" : status >= 300 || status < 200 ? "plain" : "ok");

export const STEPS = ["tunnel", "dns", "connect", "tls", "waiting", "download"] as const;
export type Step = (typeof STEPS)[number];
export interface Bar {
  step: Step;
  ms: number;
  /** Fractions of the total. */
  from: number;
  size: number;
}
/** Steps in the order they happen, each one starting where the previous ended. */
export function timingBars(t: ApiTimings): Bar[] {
  const steps = STEPS.flatMap((step) => (t[step] === null ? [] : [{ step, ms: Math.max(0, t[step]) }]));
  const total = Math.max(t.total, steps.reduce((n, s) => n + s.ms, 0)) || 1;
  let at = 0;
  return steps.map((s) => {
    const bar = { ...s, from: at / total, size: s.ms / total };
    at += s.ms;
    return bar;
  });
}

export type BodyKind = "text" | "html" | "image" | "pdf" | "binary" | "empty";
export function bodyKind(r: Pick<ApiResponse, "contentType" | "size" | "text" | "language">): BodyKind {
  if (!r.size && !r.text) return "empty";
  const type = r.contentType.split(";")[0].trim().toLowerCase();
  if (type.startsWith("image/")) return "image";
  if (type === "application/pdf") return "pdf";
  if (r.text === null) return "binary";
  return type === "text/html" || type === "application/xhtml+xml" || r.language === "html" ? "html" : "text";
}
/** For the bodies that the core no longer has. */
export const formatText = (text: string, language: ApiLanguage) => (language === "json" ? formatJson(text) : language === "xml" ? formatXml(text) : null) ?? text;

const EXTENSION: Record<string, string> = { "image/jpeg": "jpg", "image/svg+xml": "svg", "application/pdf": "pdf", "text/csv": "csv", "application/zip": "zip", "application/octet-stream": "bin" };
const BY_LANGUAGE: Record<ApiLanguage, string> = { json: "json", xml: "xml", html: "html", javascript: "js", text: "txt" };
export function fileName(r: ApiResponse, title: string): string {
  const header = r.headers.find((h) => h.name.toLowerCase() === "content-disposition")?.value ?? "";
  const encoded = /filename\*\s*=\s*utf-8''([^;]+)/i.exec(header)?.[1];
  let given = /filename\s*=\s*(?:"([^"]*)"|([^;\s]+))/i.exec(header)?.slice(1).find(Boolean);
  try {
    if (encoded) given = decodeURIComponent(encoded);
  } catch {
    // Not valid: the plain name is good enough.
  }
  const clean = (s: string) => s.replace(/[\\/:*?"<>|]|\p{Cc}/gu, "-").trim();
  if (given && clean(given)) return clean(given);
  const type = r.contentType.split(";")[0].trim().toLowerCase();
  const ext = EXTENSION[type] ?? (type.startsWith("image/") ? type.slice(6).replace(/[^\w]/g, "") : r.text === null ? "bin" : BY_LANGUAGE[r.language]);
  return `${clean(title).slice(0, 80) || "response"}.${ext}`;
}

/** A saved example, to be seen as a response. Without an id, as the core has no body for it. */
export function exampleResult(e: ApiExample): ApiResult {
  const type = e.headers.find((h) => h.key.toLowerCase() === "content-type")?.value ?? "";
  const size = new TextEncoder().encode(e.body).length;
  return {
    sent: { method: "", url: "", headers: [], body: null, bodySize: 0 },
    response: {
      id: "", status: e.status, statusText: e.statusText, protocol: "", url: "", headers: e.headers.map((h) => ({ name: h.key, value: h.value })), cookies: [], contentType: type, size, transferred: size,
      text: e.body, textTruncated: false, truncated: false, language: e.language, remoteAddress: null, reused: false, tls: null,
      timings: { tunnel: null, dns: null, connect: null, tls: null, waiting: null, download: null, total: 0 }, redirects: [],
    },
    failure: null, tests: [], logs: [], scriptErrors: [], skipped: false, scriptsBlocked: false, visualizer: false, unresolved: [],
  };
}

/** gRPC names of the status codes. */
export const GRPC_STATUS = ["OK", "CANCELLED", "UNKNOWN", "INVALID_ARGUMENT", "DEADLINE_EXCEEDED", "NOT_FOUND", "ALREADY_EXISTS", "PERMISSION_DENIED", "RESOURCE_EXHAUSTED", "FAILED_PRECONDITION", "ABORTED", "OUT_OF_RANGE", "UNIMPLEMENTED", "INTERNAL", "UNAVAILABLE", "DATA_LOSS", "UNAUTHENTICATED"] as const;
