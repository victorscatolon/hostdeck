import type { ApiRequest } from "@/ipc/bindings/ApiRequest";

/** Ignores the order of the keys, and takes a missing one as `undefined`. */
export function equal(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null || Array.isArray(a) !== Array.isArray(b)) return false;
  if (Array.isArray(a)) return a.length === (b as unknown[]).length && a.every((x, i) => equal(x, (b as unknown[])[i]));
  const x = a as Record<string, unknown>;
  const y = b as Record<string, unknown>;
  return [...new Set([...Object.keys(x), ...Object.keys(y)])].every((k) => equal(x[k], y[k]));
}

export const FIELDS = ["name", "method", "url", "query", "pathVars", "headers", "body", "auth", "scripts", "settings", "description", "grpc", "kind"] as const satisfies readonly (keyof ApiRequest)[];
export type RequestField = (typeof FIELDS)[number];
/** The place in the tree is not an edit: moving a request does not touch its unsaved changes. */
export const changedFields = (a: ApiRequest, b: ApiRequest): RequestField[] => FIELDS.filter((f) => !equal(a[f], b[f]));
export const sameRequest = (a: ApiRequest, b: ApiRequest) => !changedFields(a, b).length;

/** One side of a conflict, to read. Secrets only say that they exist. */
export function fieldText(request: ApiRequest, field: RequestField): string {
  const value = request[field];
  if (typeof value === "string") return value;
  if (field === "query" || field === "pathVars" || field === "headers") return request[field].map((p) => `${p.enabled ? "" : "// "}${p.key}: ${p.value}`).join("\n");
  if (field === "scripts") return [request.scripts.preRequest, request.scripts.test].filter(Boolean).join("\n\n");
  if (field === "auth") return [request.auth.kind, ...Object.entries(request.auth.params).map(([k, v]) => `${k}: ${v.secretId || v.credential ? "•••" : secretParam(k) && !v.value.includes("{{") && v.value ? "•••" : v.value}`)].join("\n");
  return JSON.stringify(value, null, 2);
}

const SECRET = new Set(["password", "token", "value", "clientSecret", "accessToken", "refreshToken", "secretKey", "sessionToken", "authKey", "consumerSecret", "tokenSecret", "privateKey", "secret", "passphrase", "clientToken"]);
/** The same list as `secret_auth_param` in the core. */
export const secretParam = (name: string) => SECRET.has(name);

/** For places that are not the vault: a token typed and not saved yet stays out. */
export function withoutTyped(request: ApiRequest): ApiRequest {
  const params = Object.fromEntries(Object.entries(request.auth.params).map(([k, v]) => [k, secretParam(k) && v.value && !v.value.includes("{{") ? { ...v, value: "" } : v]));
  return { ...request, auth: { ...request.auth, params } };
}
