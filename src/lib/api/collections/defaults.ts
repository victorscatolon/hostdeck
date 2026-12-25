import type { ApiAuth } from "@/ipc/bindings/ApiAuth";
import type { ApiClientCert } from "@/ipc/bindings/ApiClientCert";
import type { ApiCollection } from "@/ipc/bindings/ApiCollection";
import type { ApiEnvironment } from "@/ipc/bindings/ApiEnvironment";
import type { ApiFolder } from "@/ipc/bindings/ApiFolder";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { ApiSettings } from "@/ipc/bindings/ApiSettings";
import type { ApiValue } from "@/ipc/bindings/ApiValue";
import type { ApiVariable } from "@/ipc/bindings/ApiVariable";

export const newApiValue = (value = ""): ApiValue => ({ value, secretId: null, credential: null });
export const newApiAuth = (kind: ApiAuth["kind"] = "inherit"): ApiAuth => ({ kind, params: {}, extra: {} });
export const newApiVariable = (key = "", value = ""): ApiVariable => ({ key, value: newApiValue(value), secret: false, enabled: true, description: "" });
export const newApiSettings = (): ApiSettings => ({ followRedirects: null, maxRedirects: null, keepMethod: null, timeoutMs: null, httpVersion: null, cookies: null, encodeUrl: null });
export const newApiClientCert = (): ApiClientCert => ({ host: "", certPath: null, keyPath: null, pfxPath: null, passphrase: newApiValue() });

export const newApiCollection = (groupId: string | null = null): ApiCollection => ({
  id: "",
  name: "",
  description: "",
  groupId,
  sort: 0,
  color: null,
  favorite: false,
  environment: "none",
  hostId: null,
  variables: [],
  auth: newApiAuth("none"),
  scripts: { preRequest: "", test: "" },
  settings: newApiSettings(),
  proxy: "",
  caCerts: "",
  clientCerts: [],
  extra: {},
  link: null,
});
export const newApiFolder = (collectionId: string, parentId: string | null = null): ApiFolder => ({
  id: "",
  collectionId,
  parentId,
  name: "",
  description: "",
  sort: 0,
  variables: [],
  auth: newApiAuth(),
  scripts: { preRequest: "", test: "" },
  settings: newApiSettings(),
  extra: {},
});
export const newApiRequest = (collectionId: string, folderId: string | null = null): ApiRequest => ({
  id: "",
  collectionId,
  folderId,
  name: "",
  description: "",
  sort: 0,
  kind: "http",
  method: "GET",
  url: "",
  query: [],
  pathVars: [],
  headers: [],
  body: { mode: "none", raw: "", language: "json", urlEncoded: [], form: [], filePath: null, graphqlQuery: "", graphqlVariables: "", graphqlOperation: "" },
  auth: newApiAuth(),
  scripts: { preRequest: "", test: "" },
  settings: newApiSettings(),
  grpc: { service: "", method: "", reflection: true, protoPaths: [], includePaths: [], message: "", tls: true },
  extra: {},
});
export const newApiEnvironment = (collectionId: string | null = null): ApiEnvironment => ({
  id: "",
  name: "",
  collectionId,
  global: false,
  environment: "none",
  color: null,
  sort: 0,
  variables: [],
  extra: {},
});

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
/** Keeps from `value` what has the type found in `base`: a saved layout may be old or damaged. */
function conform<T extends object>(base: T, value: Record<string, unknown>): T {
  const out = { ...base } as Record<string, unknown>;
  for (const [key, initial] of Object.entries(base)) {
    const v = value[key];
    if (v === undefined) continue;
    if (Array.isArray(initial)) out[key] = Array.isArray(v) ? v : initial;
    else if (isObj(initial)) out[key] = !isObj(v) ? initial : Object.keys(initial).length ? conform(initial, v) : v;
    // Fields that start as null are all optional texts, numbers or switches.
    else if (initial === null ? v === null || !isObj(v) : typeof v === typeof initial) out[key] = v;
  }
  return out as T;
}
export const parseApiRequest = (value: unknown, collectionId: string): ApiRequest | null =>
  isObj(value) ? { ...conform(newApiRequest(collectionId), value), collectionId } : null;
