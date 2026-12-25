/** Fields of each kind of authentication, with the parameter names of the Postman format. */
import type { ApiAuth } from "@/ipc/bindings/ApiAuth";
import type { ApiAuthKind } from "@/ipc/bindings/ApiAuthKind";
import type { ApiFolder } from "@/ipc/bindings/ApiFolder";
import { secretParam } from "./equal";

export type AuthFieldKind = "text" | "secret" | "area" | "choice" | "flag" | "file";
export interface AuthField {
  name: string;
  kind: AuthFieldKind;
  /** `choice`: value, and key of the text when it is not a proper name. */
  options?: { value: string; label?: string }[];
  /** What the core uses when empty. */
  initial?: string;
  /** In the second block, closed at first. */
  extra?: boolean;
  when?: (get: (name: string) => string) => boolean;
}
const text = (name: string, more: Partial<AuthField> = {}): AuthField => ({ name, kind: secretParam(name) ? "secret" : "text", ...more });
const choice = (name: string, values: (string | { value: string; label: string })[], more: Partial<AuthField> = {}): AuthField => ({ name, kind: "choice", options: values.map((v) => (typeof v === "string" ? { value: v } : v)), initial: typeof values[0] === "string" ? values[0] : values[0].value, ...more });

export const GRANTS = ["authorization_code_with_pkce", "authorization_code", "client_credentials", "password_credentials", "device_code"] as const;
const grant = (...names: string[]) => (get: (name: string) => string) => names.includes(get("grant_type") || GRANTS[0]);
const hmac = (get: (name: string) => string) => (get("algorithm") || "HS256").startsWith("HS");

export const AUTH_KINDS = ["inherit", "none", "basic", "bearer", "apiKey", "digest", "oauth2", "oauth1", "awsV4", "jwt", "hawk", "ntlm"] as const satisfies readonly ApiAuthKind[];
export const AUTH_FIELDS: Record<ApiAuthKind, AuthField[]> = {
  inherit: [],
  none: [],
  unsupported: [],
  basic: [text("username"), text("password")],
  bearer: [text("token")],
  apiKey: [text("key"), text("value"), choice("in", [{ value: "header", label: "header" }, { value: "query", label: "query" }])],
  digest: [
    text("username"),
    text("password"),
    ...["realm", "nonce", "opaque", "clientNonce", "nonceCount", "qop"].map((n) => text(n, { extra: true })),
    choice("algorithm", ["MD5", "MD5-sess", "SHA-256", "SHA-256-sess"], { extra: true }),
  ],
  oauth1: [
    choice("signatureMethod", ["HMAC-SHA1", "HMAC-SHA256", "HMAC-SHA512", "RSA-SHA1", "RSA-SHA256", "RSA-SHA512", "PLAINTEXT"]),
    text("consumerKey"),
    text("consumerSecret", { when: (get) => !get("signatureMethod").startsWith("RSA") }),
    text("privateKey", { when: (get) => get("signatureMethod").startsWith("RSA") }),
    text("passphrase", { extra: true, when: (get) => get("signatureMethod").startsWith("RSA") }),
    text("token"),
    text("tokenSecret"),
    { name: "addParamsToHeader", kind: "flag", initial: "true", extra: true },
    { name: "includeBodyHash", kind: "flag", extra: true },
    ...["callback", "verifier", "realm", "timestamp", "nonce", "version"].map((n) => text(n, { extra: true })),
  ],
  oauth2: [
    choice("grant_type", GRANTS.map((v) => ({ value: v, label: v }))),
    text("authUrl", { when: grant("authorization_code", "authorization_code_with_pkce") }),
    text("deviceAuthUrl", { when: grant("device_code") }),
    text("accessTokenUrl"),
    text("clientId"),
    text("clientSecret"),
    text("username", { when: grant("password_credentials") }),
    text("password", { when: grant("password_credentials") }),
    text("scope"),
    text("accessToken"),
    text("refreshToken", { extra: true }),
    text("audience", { extra: true }),
    text("resource", { extra: true }),
    text("state", { extra: true, when: grant("authorization_code", "authorization_code_with_pkce") }),
    text("redirect_uri", { extra: true, when: grant("authorization_code", "authorization_code_with_pkce") }),
    choice("client_authentication", [{ value: "header", label: "clientHeader" }, { value: "body", label: "clientBody" }], { extra: true }),
    choice("addTokenTo", [{ value: "header", label: "header" }, { value: "queryParams", label: "query" }], { extra: true }),
    text("headerPrefix", { extra: true, initial: "Bearer" }),
  ],
  awsV4: [text("accessKey"), text("secretKey"), text("region", { initial: "us-east-1" }), text("service"), text("sessionToken"), { name: "addAuthDataToQuery", kind: "flag", extra: true }],
  hawk: [text("authId"), text("authKey"), choice("algorithm", ["sha256", "sha1"]), ...["user", "nonce", "extraData", "app", "delegation", "timestamp"].map((n) => text(n, { extra: true })), { name: "includePayloadHash", kind: "flag", extra: true }],
  ntlm: [text("username"), text("password"), text("domain"), text("workstation", { extra: true })],
  jwt: [
    choice("algorithm", ["HS256", "HS384", "HS512", "RS256", "RS384", "RS512", "PS256", "PS384", "PS512", "ES256", "ES384"]),
    text("secret", { when: hmac }),
    { name: "isSecretBase64Encoded", kind: "flag", when: hmac },
    text("privateKey", { when: (get) => !hmac(get) }),
    text("passphrase", { extra: true, when: (get) => !hmac(get) }),
    { name: "payload", kind: "area", initial: "{}" },
    { name: "header", kind: "area", initial: "{}", extra: true },
    choice("addTokenTo", [{ value: "header", label: "header" }, { value: "queryParam", label: "query" }], { extra: true }),
    text("headerPrefix", { extra: true, initial: "Bearer" }),
    text("queryParamKey", { extra: true, initial: "token", when: (get) => get("addTokenTo") === "queryParam" }),
  ],
};
export const visibleFields = (auth: ApiAuth) => {
  const get = (name: string) => auth.params[name]?.value ?? "";
  return AUTH_FIELDS[auth.kind].filter((f) => !f.when || f.when(get));
};

export interface AuthSource {
  auth: ApiAuth;
  /** Name of the folder; `null` is the collection. */
  folder: string | null;
}
/** Where an inherited authentication comes from: the nearest folder that defines one, then the collection. */
export function inheritedAuth(folderId: string | null, folders: readonly ApiFolder[], collection: ApiAuth): AuthSource {
  const byId = new Map(folders.map((f) => [f.id, f]));
  const seen = new Set<string>();
  for (let f = byId.get(folderId ?? ""); f && !seen.has(f.id); f = byId.get(f.parentId ?? "")) {
    if (f.auth.kind !== "inherit") return { auth: f.auth, folder: f.name };
    seen.add(f.id);
  }
  return { auth: collection.kind === "inherit" ? { ...collection, kind: "none" } : collection, folder: null };
}
