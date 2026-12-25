/** Answers of the simulated servers: by address, with the steps, the scripts' tests and the failures of the real thing. */
import type { ApiBodyMode } from "@/ipc/bindings/ApiBodyMode";
import type { ApiCertificate } from "@/ipc/bindings/ApiCertificate";
import type { ApiFailure } from "@/ipc/bindings/ApiFailure";
import type { ApiHeader } from "@/ipc/bindings/ApiHeader";
import type { ApiLanguage } from "@/ipc/bindings/ApiLanguage";
import type { ApiLog } from "@/ipc/bindings/ApiLog";
import type { ApiPhase } from "@/ipc/bindings/ApiPhase";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { ApiResponse } from "@/ipc/bindings/ApiResponse";
import type { ApiResult } from "@/ipc/bindings/ApiResult";
import type { ApiScriptError } from "@/ipc/bindings/ApiScriptError";
import type { ApiScripts } from "@/ipc/bindings/ApiScripts";
import type { ApiTest } from "@/ipc/bindings/ApiTest";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import type { ErrorCode } from "@/ipc/bindings/ErrorCode";
import { json } from "./api-data";

export const CERTIFICATE: ApiCertificate = {
  subject: "CN=self-signed.internal.example.com", issuer: "CN=self-signed.internal.example.com", names: ["self-signed.internal.example.com"],
  notBefore: Date.UTC(2026, 0, 10), notAfter: Date.UTC(2027, 0, 10), fingerprint: "SHA256:4f9b2c1d8e7a6b5c4d3e2f1a0b9c8d7e6f5a4b3c2d1e0f9a8b7c6d5e4f3a2b1c",
};
const PUBLIC: ApiCertificate = { subject: "CN=shop.example.com", issuer: "CN=Example CA R3, O=Example Trust", names: ["shop.example.com", "*.shop.example.com"], notBefore: Date.UTC(2026, 9, 1), notAfter: Date.UTC(2027, 0, 29), fingerprint: "SHA256:0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9" };
const ORDERS = Array.from({ length: 20 }, (_, i) => ({
  // Above 2^53, as text in the source: JSON.parse would change it.
  id: `@90071992547${String(409_930 + i * 7).padStart(8, "0")}@`,
  status: ["paid", "shipped", "delivered"][i % 3], total: `${120 + i * 13}.90`, customer: { id: 4821 + i, name: ["Ana Lima", "Caio Reis", "Lia Prado"][i % 3] }, createdAt: `2026-11-${String(18 - (i % 9)).padStart(2, "0")}T14:32:00Z`,
}));
const big = (text: string) => text.replaceAll(/"@(\d+)@"/g, "$1");

interface Answer { status: number; statusText: string; body: string; language: ApiLanguage; type: string; headers?: ApiHeader[] }
const answer = (status: number, statusText: string, value: unknown, headers?: ApiHeader[]): Answer => ({ status, statusText, body: value === null ? "" : big(json(value)), language: "json", type: "application/json; charset=utf-8", headers });

function respond(method: string, url: string, r: ApiRequest): Answer {
  const path = url.replace(/^\w+:\/\/[^/]+/, "").replace(/\?.*$/, "");
  if (/\/orders\/[^/]+$/.test(path) && method === "GET") return answer(200, "OK", { ...ORDERS[0], items: [{ sku: "TEA-250", quantity: 2, price: "18.90" }, { sku: "MUG-01", quantity: 1, price: "42.00" }], history: [{ status: "created" }, { status: "paid" }] });
  if (/\/orders\/[^/]+$/.test(path) && method === "DELETE") return answer(409, "Conflict", { error: "already_shipped", message: "The order left the warehouse and can no longer be cancelled." });
  if (path.endsWith("/orders") && method === "POST") return answer(201, "Created", { ...ORDERS[1], status: "created" }, [{ name: "Location", value: "/v2/orders/9007199254740994" }]);
  if (path.endsWith("/orders")) return answer(200, "OK", { orders: ORDERS, page: 1, total: 1842 });
  if (path.endsWith("/customers")) return answer(200, "OK", { customers: ORDERS.slice(0, 6).map((o) => o.customer), total: 311 });
  if (path.endsWith("/session")) return answer(200, "OK", { token: "example-session-token", expiresIn: 3600 }, [{ name: "Set-Cookie", value: "session=example-session; Path=/; HttpOnly; Secure; SameSite=Lax" }]);
  if (path.endsWith("/health")) return { status: 200, statusText: "OK", body: "ok\n", language: "text", type: "text/plain" };
  if (path.endsWith("/graphql")) return answer(200, "OK", { data: { products: [{ id: "p1", name: "Green tea, 250 g", price: "18.90" }, { id: "p2", name: "Black tea, 100 g", price: "11.50" }] } });
  if (path.endsWith("/charges")) return answer(200, "OK", { charges: [{ id: "ch_example", amount: 1290, currency: "BRL", status: "paid" }] });
  if (path.endsWith("/page")) return { status: 200, statusText: "OK", body: "<!doctype html>\n<html>\n  <body>\n    <h1>Status</h1>\n    <p>All systems running.</p>\n  </body>\n</html>\n", language: "html", type: "text/html" };
  if (path.endsWith("/missing")) return answer(404, "Not Found", { error: "not_found" });
  if (path.endsWith("/empty") || method === "HEAD") return { status: 204, statusText: "No Content", body: "", language: "text", type: "" };
  return answer(200, "OK", { method, path, query: Object.fromEntries(r.query.filter((q) => q.enabled).map((q) => [q.key, q.value])), received: r.body.mode });
}

const DYNAMIC: Record<string, () => string> = { $guid: () => "0b1c7f5e-6d0f-4c0e-9d59-3a1f0f6d2b11", $timestamp: () => String(Math.floor(Date.now() / 1000)), $randomEmail: () => "casey@example.net", $randomInt: () => "421" };
/** Replaces the variables, as the core does; secrets become `***`. */
export function filler(variables: ApiVisibleVariable[]) {
  const values = new Map(variables.filter((v) => !v.dynamic).map((v) => [v.key, v.secret ? "***" : v.value]));
  const unresolved = new Set<string>();
  const fill = (text: string, depth = 0): string =>
    text.replaceAll(/\{\{\s*([^{}]+?)\s*\}\}/g, (all: string, name: string) => {
      const value = values.get(name) ?? DYNAMIC[name]?.();
      if (value === undefined) return unresolved.add(name), all;
      return depth < 5 ? fill(value, depth + 1) : value;
    });
  return { fill, unresolved };
}
const BODY_TYPE: Partial<Record<ApiBodyMode, string>> = { urlEncoded: "application/x-www-form-urlencoded", formData: "multipart/form-data; boundary=hostdeck", graphql: "application/json" };

/** Names of the tests in the scripts. Only the expected status is checked. */
function runTests(source: string, status: number, elapsed: number): ApiTest[] {
  const parts = source.split(/(?=pm\.test\()/).filter((p) => p.startsWith("pm.test("));
  return parts.map((part): ApiTest => {
    const name = /pm\.test(?:\.skip)?\(\s*(["'`])(.*?)\1/.exec(part)?.[2] ?? "test";
    const expected = /to\.have\.status\((\d+)\)/.exec(part)?.[1];
    if (expected && Number(expected) !== status) return { name, status: "failed", message: `expected response to have status code ${expected} but got ${status}` };
    const below = /responseTime\)\.to\.be\.below\((\d+)\)/.exec(part)?.[1];
    if (below && elapsed >= Number(below)) return { name, status: "failed", message: `expected ${elapsed} to be below ${below}` };
    return { name, status: "passed", message: null };
  });
}

export interface SendInput {
  request: ApiRequest;
  variables: ApiVisibleVariable[];
  /** Of the collection, the folders and the request, in the order they run. */
  scripts: { origin: string; scripts: ApiScripts }[];
  allowed: boolean;
  viaHost: boolean;
  trusted: Record<string, string>;
}
export type Outcome = { result: ApiResult; body: string; steps: ApiPhase[]; elapsed: number };

export function send({ request: r, variables, scripts, allowed, viaHost, trusted }: SendInput, responseId: string): Outcome {
  const { fill, unresolved } = filler(variables);
  const method = r.method || "GET";
  let url = fill(r.url);
  for (const p of r.pathVars) url = url.replace(new RegExp(`:${p.key}(?=/|$)`), encodeURIComponent(fill(p.value)));
  const query = r.query.filter((q) => q.enabled).map((q) => `${encodeURIComponent(fill(q.key))}=${encodeURIComponent(fill(q.value))}`).join("&");
  if (query) url += (url.includes("?") ? "&" : "?") + query;
  const host = /^\w+:\/\/([^/]+)/.exec(url)?.[1] ?? url;
  const sentBody = r.body.mode === "raw" ? fill(r.body.raw) : r.body.mode === "urlEncoded" ? r.body.urlEncoded.map((p) => `${p.key}=${encodeURIComponent(fill(p.value))}`).join("&") : r.body.mode === "graphql" ? json({ query: r.body.graphqlQuery, variables: r.body.graphqlVariables }) : null;
  const headers: ApiHeader[] = [
    { name: "Host", value: host },
    { name: "User-Agent", value: "Hostdeck/0.1.0" },
    ...r.headers.filter((h) => h.enabled && h.key).map((h) => ({ name: h.key, value: fill(h.value) })),
    ...(r.auth.kind === "none" ? [] : [{ name: "Authorization", value: "***" }]),
    ...(sentBody === null ? [] : [{ name: "Content-Type", value: BODY_TYPE[r.body.mode] ?? "application/json" }]),
  ];
  const source = scripts.map((s) => ({ origin: s.origin, pre: s.scripts.preRequest, test: s.scripts.test }));
  const exists = source.some((s) => s.pre.trim() || s.test.trim());
  const at = Date.now();
  const logs: ApiLog[] = [];
  const scriptErrors: ApiScriptError[] = [];
  if (allowed) {
    for (const s of source) {
      for (const [, text] of s.pre.matchAll(/console\.log\(\s*["'`](.*?)["'`]/g)) logs.push({ level: "log", text, at, request: null, status: null });
      const line = s.pre.split("\n").findIndex((l) => l.includes("undefinedName")) + 1;
      if (line) scriptErrors.push({ stage: "preRequest", origin: s.origin, message: "ReferenceError: undefinedName is not defined", line, column: 1 });
    }
  }
  const result: ApiResult = {
    sent: { method, url, headers, body: sentBody, bodySize: sentBody?.length ?? 0 }, response: null, failure: null, tests: [], logs, scriptErrors,
    skipped: allowed && source.some((s) => s.pre.includes("skipRequest")), scriptsBlocked: exists && !allowed, visualizer: allowed && source.some((s) => s.test.includes("pm.visualizer")), unresolved: [...unresolved],
  };
  const steps: ApiPhase[] = ["preparing", ...(exists && allowed ? ["preRequest" as const] : []), ...(viaHost ? ["tunnel" as const] : [])];
  const failed = (phase: ApiPhase, code: ErrorCode, message: string, extra: Partial<ApiFailure> = {}, elapsed = 120): Outcome => ({
    result: { ...result, failure: { phase, error: { code, message, detail: null }, certificate: null, address: null, ...extra } }, body: "", steps: [...steps, "dns", ...(phase === "dns" ? [] : (["connect"] as const)), ...(["dns", "connect"].includes(phase) ? [] : [phase])], elapsed,
  });
  if (result.skipped) return { result, body: "", steps, elapsed: 5 };
  if (scriptErrors.length) return { result, body: "", steps, elapsed: 5 };
  if (!url || host.includes("{{")) return failed("dns", "invalidInput", `the address is not valid: ${url || "(empty)"}`);
  if (url.includes("retired.")) return failed("dns", "network", `could not find the address of ${host}`);
  if (url.includes("slow-report")) return failed("waiting", "timeout", "no answer in 2000 ms", {}, 2000);
  if (url.includes("refused")) return failed("connect", "network", `connection refused by ${host}`);
  if (url.includes("self-signed.") && trusted[`${host}:443`] !== CERTIFICATE.fingerprint) return failed("tls", "network", "the certificate was not issued by a known authority", { certificate: CERTIFICATE, address: `${host}:443` });

  const reply = respond(method, url, r);
  const tls = url.startsWith("https");
  const elapsed = 140 + (reply.body.length % 90);
  const response: ApiResponse = {
    id: responseId, status: reply.status, statusText: reply.statusText, protocol: tls ? "HTTP/2" : "HTTP/1.1", url,
    headers: [...(reply.type ? [{ name: "content-type", value: reply.type }] : []), { name: "content-length", value: String(reply.body.length) }, { name: "date", value: "Wed, 18 Nov 2026 14:32:08 GMT" }, { name: "server", value: "nginx" }, { name: "x-request-id", value: "0b1c7f5e-6d0f-4c0e-9d59-3a1f0f6d2b11" }, ...(reply.headers ?? [])],
    cookies: reply.headers?.some((h) => h.name === "Set-Cookie") ? [{ name: "session", value: "example-session", domain: host, path: "/", expires: null, secure: true, httpOnly: true, sameSite: "Lax", hostOnly: true }] : [],
    contentType: reply.type, size: reply.body.length, transferred: Math.ceil(reply.body.length * 0.4) + 240, text: reply.body, textTruncated: false, truncated: false, language: reply.language,
    remoteAddress: "203.0.113.20:443", reused: false,
    tls: tls ? { protocol: "TLS 1.3", cipher: "TLS_AES_256_GCM_SHA384", chain: [url.includes("self-signed.") ? CERTIFICATE : PUBLIC], pinned: url.includes("self-signed.") } : null,
    timings: { tunnel: viaHost ? 21.4 : null, dns: 8.2, connect: 14.1, tls: tls ? 26.7 : null, waiting: elapsed - 60, download: 4.9, total: elapsed },
    redirects: [],
  };
  return { result: { ...result, response, tests: allowed ? source.flatMap((s) => runTests(s.test, reply.status, elapsed)) : [] }, body: reply.body, steps: [...steps, "dns", "connect", ...(tls ? ["tls" as const] : []), "waiting", "download", ...(exists && allowed ? ["tests" as const] : [])], elapsed };
}
