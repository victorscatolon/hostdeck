/** API client in the simulator: the commands of that section, in memory. */
import type { ApiAuth } from "@/ipc/bindings/ApiAuth";
import type { ApiBodyText } from "@/ipc/bindings/ApiBodyText";
import type { ApiCall } from "@/ipc/bindings/ApiCall";
import type { ApiCollection } from "@/ipc/bindings/ApiCollection";
import type { ApiCookie } from "@/ipc/bindings/ApiCookie";
import type { ApiEnvironment } from "@/ipc/bindings/ApiEnvironment";
import type { ApiExample } from "@/ipc/bindings/ApiExample";
import type { ApiExportOptions } from "@/ipc/bindings/ApiExportOptions";
import type { ApiExportSummary } from "@/ipc/bindings/ApiExportSummary";
import type { ApiFolder } from "@/ipc/bindings/ApiFolder";
import type { ApiHistoryEntry } from "@/ipc/bindings/ApiHistoryEntry";
import type { ApiImportItem } from "@/ipc/bindings/ApiImportItem";
import type { ApiImportOptions } from "@/ipc/bindings/ApiImportOptions";
import type { ApiImportPreview } from "@/ipc/bindings/ApiImportPreview";
import type { ApiImportSource } from "@/ipc/bindings/ApiImportSource";
import type { ApiImportSummary } from "@/ipc/bindings/ApiImportSummary";
import type { ApiItemRef } from "@/ipc/bindings/ApiItemRef";
import type { ApiLocal } from "@/ipc/bindings/ApiLocal";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { ApiRequestDoc } from "@/ipc/bindings/ApiRequestDoc";
import type { ApiRequestMeta } from "@/ipc/bindings/ApiRequestMeta";
import type { ApiResponse } from "@/ipc/bindings/ApiResponse";
import type { ApiRunEvent } from "@/ipc/bindings/ApiRunEvent";
import type { ApiRunOptions } from "@/ipc/bindings/ApiRunOptions";
import type { ApiRunSummary } from "@/ipc/bindings/ApiRunSummary";
import type { ApiScope } from "@/ipc/bindings/ApiScope";
import type { ApiScriptAccess } from "@/ipc/bindings/ApiScriptAccess";
import type { ApiScripts } from "@/ipc/bindings/ApiScripts";
import type { ApiScriptText } from "@/ipc/bindings/ApiScriptText";
import type { ApiSearchHit } from "@/ipc/bindings/ApiSearchHit";
import type { ApiSendEvent } from "@/ipc/bindings/ApiSendEvent";
import type { ApiSpecChange } from "@/ipc/bindings/ApiSpecChange";
import type { ApiStreamEvent } from "@/ipc/bindings/ApiStreamEvent";
import type { ApiTree } from "@/ipc/bindings/ApiTree";
import type { ApiValue } from "@/ipc/bindings/ApiValue";
import type { ApiVariable } from "@/ipc/bindings/ApiVariable";
import type { ApiVisibleVariable } from "@/ipc/bindings/ApiVisibleVariable";
import type { ErrorCode } from "@/ipc/bindings/ErrorCode";
import { newApiCollection, newApiEnvironment, newApiFolder, newApiRequest, newApiVariable } from "@/lib/api/collections/defaults";
import { apiSamples, json, newLocal, param } from "./api-data";
import { filler, send, type Outcome } from "./api-send";
import { now } from "./data";

/* eslint-disable @typescript-eslint/no-explicit-any, @typescript-eslint/no-unsafe-return, @typescript-eslint/no-unsafe-argument, @typescript-eslint/no-unsafe-assignment, @typescript-eslint/no-unsafe-member-access, @typescript-eslint/no-unsafe-call */
type Args = Record<string, any>;
interface Host {
  emit: (event: string, payload: unknown) => void;
  fail: (code: ErrorCode, message?: string, detail?: string | null) => never;
  sender: <T>(channel: { id: number }) => (message: T) => void;
  cancelled: (opId: string) => boolean;
  locked: () => boolean;
  history: () => boolean;
  connect: (hostId: string) => Promise<void>;
}
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value)) as T;
const SECRET_AUTH = new Set(["password", "token", "value", "clientSecret", "accessToken", "refreshToken", "secretKey", "sessionToken", "authKey", "consumerSecret", "tokenSecret", "privateKey", "secret", "passphrase", "clientToken"]);

export function apiMock({ emit, fail, sender, cancelled, locked, history: keepsHistory, connect }: Host) {
  const params = new URLSearchParams(location.search);
  const state = apiSamples(params.has("empty"));
  const scripts = new Map<string, ApiScriptAccess>([["a-pay", "ask"]]);
  const history: ApiHistoryEntry[] = [];
  const responses = new Map<string, { body: string; response: ApiResponse }>();
  const streams = new Map<string, { emit: (e: ApiStreamEvent) => void; grpc: boolean }>();
  const runs = new Map<string, ApiRunSummary>();
  const written: { cmd: string; path: string }[] = [];
  let next = 1;
  const newId = (kind: string) => `${kind}-new-${next++}`;

  const changed = (collections: string[], environments = false) => void setTimeout(() => emit("api:changed", { collections, environments }));
  const collectionOf = (id: string): ApiCollection => state.collections.find((c) => c.id === id) ?? fail("notFound", id);
  const requestOf = (id: string): ApiRequest => state.requests.find((r) => r.id === id) ?? fail("notFound", id);
  const localOf = (id: string): ApiLocal => {
    const known = state.locals.get(id);
    if (known) return known;
    const created = newLocal(id);
    state.locals.set(id, created);
    return created;
  };
  const revisionOf = (r: ApiRequest) => {
    const text = JSON.stringify(r);
    return `${text.length}:${Array.from(text).reduce((n, ch) => (n * 31 + ch.charCodeAt(0)) % 1_000_000_007, 7)}`;
  };

  // Secrets: what was typed moves to the vault and does not come back.
  const seal = (v: ApiValue): ApiValue => (v.credential || !v.value || v.value.includes("{{") ? v : { value: "", secretId: v.secretId ?? newId("s"), credential: null });
  const sealVariables = (list: ApiVariable[]) => list.map((v) => (v.secret ? { ...v, value: seal(v.value) } : v));
  const sealAuth = (auth: ApiAuth): ApiAuth => ({ ...auth, params: Object.fromEntries(Object.entries(auth.params).map(([k, v]) => [k, v && SECRET_AUTH.has(k) ? seal(v) : v])) });
  const put = <T extends { id: string }>(list: T[], value: T, kind: string): T => {
    const saved = { ...value, id: value.id || newId(kind) };
    const at = list.findIndex((x) => x.id === saved.id);
    if (at >= 0) list[at] = saved;
    else list.push(saved);
    return saved;
  };

  // Tree
  const bySort = (a: { sort: number }, b: { sort: number }) => a.sort - b.sort;
  const foldersOf = (id: string) => state.folders.filter((f) => f.collectionId === id).sort(bySort);
  const requestsOf = (id: string) => state.requests.filter((r) => r.collectionId === id).sort(bySort);
  const chain = (folderId: string | null): ApiFolder[] => {
    const folder = state.folders.find((f) => f.id === folderId);
    return folder ? [...chain(folder.parentId), folder] : [];
  };
  const pathOf = (folderId: string | null) => chain(folderId).map((f) => f.name).join(" / ");
  const metaOf = (r: ApiRequest): ApiRequestMeta => ({
    id: r.id, folderId: r.folderId, name: r.name, sort: r.sort, kind: r.kind, method: r.method, url: r.url,
    examples: state.examples.filter((x) => x.requestId === r.id).length, draft: r.id in localOf(r.collectionId).drafts,
  });
  const treeOf = (id: string): ApiTree => {
    const { link } = collectionOf(id);
    if (link?.error) return fail(link.error.code, link.error.message);
    return { folders: foldersOf(id), requests: requestsOf(id).map(metaOf), problems: state.problems.get(id) ?? [], scripts: scripts.get(id) ?? "allowed" };
  };
  /** Requests of the tree in the order it shows them: folders first. */
  const inOrder = (id: string, parent: string | null = null): ApiRequest[] => [
    ...foldersOf(id).filter((f) => f.parentId === parent).flatMap((f) => inOrder(id, f.id)),
    ...requestsOf(id).filter((r) => r.folderId === parent),
  ];
  const within = (folderId: string): Set<string> => {
    const ids = new Set([folderId]);
    for (let grew = true; grew; ) {
      grew = false;
      for (const f of state.folders) if (f.parentId && ids.has(f.parentId) && !ids.has(f.id)) grew = !!ids.add(f.id);
    }
    return ids;
  };

  // Variables
  function variables(collectionId: string, folderId: string | null, environmentId: string | null, values?: Record<string, string>): ApiVisibleVariable[] {
    const collection = collectionOf(collectionId);
    const environment = state.environments.find((e) => e.id === environmentId);
    const out = new Map<string, ApiVisibleVariable>();
    const add = (list: ApiVariable[], scope: ApiScope, origin: string, at: string) => {
      const own = localOf(collectionId).values[at] ?? {};
      for (const v of [...list].reverse()) if (v.enabled && v.key && !out.has(v.key)) out.set(v.key, { key: v.key, value: v.secret ? "" : (own[v.key]?.value ?? v.value.value), secret: v.secret, scope, origin, local: v.key in own, dynamic: false });
    };
    for (const [key, value] of Object.entries(values ?? {})) out.set(key, { key, value, secret: false, scope: "data", origin: "", local: false, dynamic: false });
    if (environment) add(environment.variables, "environment", environment.name, environment.id);
    for (const f of chain(folderId).reverse()) add(f.variables, "folder", f.name, f.id);
    add(collection.variables, "collection", collection.name, "collection");
    add(state.environments.find((e) => e.global)?.variables ?? [], "global", "", "globals");
    for (const key of ["$guid", "$timestamp", "$randomInt", "$randomEmail"]) out.set(key, { key, value: "", secret: false, scope: "global", origin: "", local: false, dynamic: true });
    return [...out.values()];
  }

  // Sending
  const scriptsOf = (r: ApiRequest): { origin: string; scripts: ApiScripts }[] => [
    { origin: "collection", scripts: collectionOf(r.collectionId).scripts },
    ...chain(r.folderId).map((f) => ({ origin: f.name, scripts: f.scripts })),
    { origin: r.name || "request", scripts: r.scripts },
  ];
  const hostFor = (call: Pick<ApiCall, "hostId">, collectionId: string) => call.hostId ?? collectionOf(collectionId).hostId ?? "";
  function perform(r: ApiRequest, environmentId: string | null, hostId: string, data?: Record<string, string>): Outcome {
    const id = newId("res");
    const outcome = send({ request: r, variables: variables(r.collectionId, r.folderId, environmentId, data), scripts: scriptsOf(r), allowed: (scripts.get(r.collectionId) ?? "allowed") === "allowed", viaHost: hostId !== "", trusted: localOf(r.collectionId).trustedCerts }, id);
    const { response, failure } = outcome.result;
    if (response) responses.set(id, { body: outcome.body, response });
    if (response?.cookies.length) state.cookies.set(r.collectionId, [...(state.cookies.get(r.collectionId) ?? []).filter((c) => !response.cookies.some((x) => x.name === c.name)), ...response.cookies]);
    if (keepsHistory())
      history.unshift({
        item: {
          id: newId("hist"), collectionId: r.collectionId, requestId: state.requests.some((x) => x.id === r.id) ? r.id : null, name: r.name, method: outcome.result.sent.method, url: outcome.result.sent.url, status: response?.status ?? null,
          error: failure?.error?.message ?? null, elapsedMs: outcome.elapsed, size: response?.size ?? 0, at: Date.now(), environment: state.environments.find((e) => e.id === environmentId)?.name ?? "",
        },
        request: clone(r), result: outcome.result,
      });
    return outcome;
  }
  async function apiSend(a: Args) {
    const call = clone(a.call as ApiCall);
    const r = call.request;
    if (!r.url.trim()) fail("invalidInput", "the request has no address");
    const say = sender<ApiSendEvent>(a.channel);
    const hostId = hostFor(call, r.collectionId);
    const outcome = perform(r, call.environmentId, hostId);
    const pause = async (ms: number) => {
      for (let left = ms; left > 0; left -= 40) {
        if (cancelled(a.opId)) fail("cancelled");
        await wait(Math.min(40, left));
      }
      if (cancelled(a.opId)) fail("cancelled");
    };
    for (const phase of outcome.steps) {
      say({ type: "phase", phase });
      if (phase === "tunnel") await connect(hostId);
      await pause(phase === "waiting" ? Math.max(params.has("slow") ? 4000 : 120, outcome.elapsed - 60) : 25);
      if (phase === "download" && outcome.result.response) say({ type: "progress", received: outcome.result.response.size, total: outcome.result.response.size });
    }
    const { response } = outcome.result;
    if (response && r.headers.some((h) => h.enabled && h.value.includes("text/event-stream"))) {
      const live = { ...response, contentType: "text/event-stream", text: "", size: 0, language: "text" as const };
      say({ type: "streaming", response: live });
      const lines: string[] = [];
      for (const [i, step] of ["queued", "building", "testing", "publishing", "done"].entries()) {
        await pause(params.has("slow") ? 2000 : 250);
        const data = JSON.stringify({ deploy: 318, step });
        lines.push(`id: ${i + 1}\nevent: deploy\ndata: ${data}\n`);
        say({ type: "event", event: { at: Date.now(), id: String(i + 1), event: "deploy", data } });
      }
      const text = lines.join("\n");
      responses.set(response.id, { body: text, response: live });
      return { ...outcome.result, response: { ...live, text, size: text.length } };
    }
    return outcome.result;
  }

  // Conversations
  const GRPC = [{ name: "stock.v1.StockService", methods: [
    { name: "Get", clientStreaming: false, serverStreaming: false, template: json({ sku: "" }) },
    { name: "Watch", clientStreaming: false, serverStreaming: true, template: json({ sku: "" }) },
    { name: "Adjust", clientStreaming: true, serverStreaming: true, template: json({ sku: "", quantity: 0 }) },
  ] }];
  async function openStream(a: Args) {
    const { request: r, environmentId, hostId } = a.call as ApiCall;
    const say = sender<ApiStreamEvent>(a.channel);
    const id = newId("stream");
    const via = hostFor({ hostId }, r.collectionId);
    if (via) await connect(via);
    await wait(150);
    if (cancelled(a.opId)) fail("cancelled");
    const { fill } = filler(variables(r.collectionId, r.folderId, environmentId));
    const url = fill(r.url);
    const probe = send({ request: { ...newApiRequest(r.collectionId), url: "http://localhost/health" }, variables: [], scripts: [], allowed: true, viaHost: via !== "", trusted: {} }, id).result.response!;
    const grpc = r.kind === "grpc";
    streams.set(id, { emit: say, grpc });
    const receive = (value: unknown) => {
      const data = json(value);
      if (streams.has(id)) say({ type: "message", message: { direction: "received", at: Date.now(), data, binary: false, size: data.length } });
    };
    setTimeout(() => {
      if (url.includes("refused")) return say({ type: "failed", failure: { phase: "connect", error: { code: "network", message: `connection refused by ${url}`, detail: null }, certificate: null, address: null } });
      say({ type: "open", response: { ...probe, url, status: grpc ? 200 : 101, statusText: grpc ? "OK" : "Switching Protocols", text: null, size: 0 } });
      if (!grpc) return void setTimeout(() => receive({ type: "welcome", channel: "orders" }), 80);
      const data = fill(r.grpc.message);
      say({ type: "message", message: { direction: "sent", at: Date.now(), data, binary: false, size: data.length } });
      const streaming = GRPC[0].methods.find((m) => m.name === r.grpc.method)?.serverStreaming;
      for (let i = 0; i < (streaming ? 3 : 1); i++) setTimeout(() => receive({ sku: "TEA-250", available: 42 - i }), 120 * (i + 1));
      setTimeout(() => {
        if (streams.delete(id)) say({ type: "closed", code: 0, reason: "OK", headers: [] });
      }, streaming ? 520 : 240);
    });
    return id;
  }

  // Files
  const CURL = /^\s*curl\s/;
  function parseCurl(text: string): ApiRequest | null {
    if (!CURL.test(text)) return null;
    const url = /https?:\/\/[^\s'"]+/.exec(text)?.[0] ?? "";
    const [address, query = ""] = url.split("?");
    const data = /(?:-d|--data(?:-raw)?)\s+(['"])([\s\S]*?)\1/.exec(text)?.[2];
    const r = newApiRequest("");
    return {
      ...r, method: /-X\s*(\w+)/.exec(text)?.[1] ?? (data ? "POST" : "GET"), name: address.replace(/^https?:\/\//, ""), url: address,
      query: [...new URLSearchParams(query)].map(([k, v]) => param(k, v)),
      headers: [...text.matchAll(/-H\s+(['"])([^:]+):\s*(.*?)\1/g)].map((m) => param(m[2], m[3])),
      body: data === undefined ? r.body : { ...r.body, mode: "raw", language: "json", raw: data },
    };
  }
  const BLANK: ApiImportItem = { id: "", format: "postman21", name: "", source: "", folders: 0, requests: 0, examples: 0, variables: 0, environments: 0, scripts: 0, secrets: 0, sample: [], notes: [], error: null };
  function itemsOf(source: ApiImportSource, options: ApiImportOptions): ApiImportItem[] {
    if (source.type === "text") {
      const curl = parseCurl(source.value);
      if (curl) return [{ ...BLANK, id: "curl", format: "curl", name: curl.name, requests: 1, sample: [`${curl.method} ${curl.url}`], notes: curl.headers.some((h) => /authorization/i.test(h.key)) ? [{ level: "info", code: "secretInPlainField", place: curl.name, detail: "Authorization" }] : [] }];
      const lines = source.value.trim().split("\n");
      if (lines.every((l) => /^\w+=/.test(l))) return [{ ...BLANK, id: "env", format: "dotenv", name: "Environment", variables: lines.length, environments: 1 }];
      if (!/openapi|swagger|"info"/.test(source.value)) return fail("unsupported", "the text is not in a known format");
    }
    if (source.type === "url" && !/^https?:\/\//.test(source.value)) return fail("invalidInput", source.value);
    const openapi = (id: string, name: string): ApiImportItem => ({
      ...BLANK, id, format: "openapi31", name: "Petstore", source: name, folders: options.groupByPath ? 2 : 3, requests: 14, examples: 9, variables: 1, sample: ["GET /pets", "POST /pets", "GET /pets/{petId}", "PUT /pets/{petId}"],
      notes: [...(options.externalRefs ? [] : [{ level: "skipped" as const, code: "externalRef" as const, place: "Pets / Create a pet", detail: "schemas/pet.yaml" }]), { level: "lossy", code: "unsupportedAuth", place: "Store", detail: "mutualTLS" }],
    });
    if (source.type !== "paths") return [openapi("spec", source.type === "url" ? source.value : "")];
    return source.value.map((path, i): ApiImportItem => {
      const name = path.split(/[\\/]/).pop()!;
      if (/broken/.test(name)) return { ...BLANK, id: `f${i}`, name, source: path, error: { code: "invalidInput", message: "unexpected end of file, line 41", detail: null } };
      if (/\.ya?ml$|openapi/.test(name)) return openapi(`f${i}`, path);
      if (/environment/.test(name)) return { ...BLANK, id: `f${i}`, format: "postmanEnvironment", name: "Billing (sandbox)", source: path, variables: 5, environments: 1, secrets: 2 };
      return {
        ...BLANK, id: `f${i}`, name: "Billing API", source: path, folders: 4, requests: 23, examples: 6, variables: 3, scripts: 8, secrets: 1, sample: ["GET /invoices", "POST /invoices", "GET /invoices/:id", "POST /invoices/:id/send"],
        notes: [
          { level: "info", code: "secretInPlainField", place: "Invoices / Send an invoice", detail: "X-Api-Key" },
          { level: "lossy", code: "localFile", place: "Invoices / Attach a file", detail: "contract.pdf" },
          { level: "lossy", code: "localFile", place: "Customers / Import", detail: "customers.csv" },
          { level: "skipped", code: "tlsCheckOff", place: "Webhooks / Test", detail: "strictSSL" },
        ],
      };
    });
  }
  function runImport(source: ApiImportSource, options: ApiImportOptions, ids: string[]): ApiImportSummary {
    const chosen = itemsOf(source, options).filter((i) => ids.includes(i.id) && !i.error);
    const summary: ApiImportSummary = { collectionIds: [], environmentIds: [], requests: 0, notes: chosen.flatMap((i) => i.notes) };
    for (const item of chosen) {
      if (item.environments) {
        summary.environmentIds.push(put(state.environments, { ...newApiEnvironment(options.collectionId), name: item.name, variables: [newApiVariable("base", "https://sandbox.billing.example.com"), { ...newApiVariable("key"), secret: true, value: seal({ value: "imported", secretId: null, credential: null }) }] }, "e").id);
        continue;
      }
      const collection = options.collectionId ? collectionOf(options.collectionId) : put(state.collections, { ...newApiCollection(options.groupId), name: item.name, hostId: options.hostId, variables: [newApiVariable("base", "https://billing.example.com")] }, "a");
      const curl = source.type === "text" ? parseCurl(source.value) : null;
      if (curl) put(state.requests, { ...curl, collectionId: collection.id, sort: state.requests.length }, "ar");
      else {
        const folder = put(state.folders, { ...newApiFolder(collection.id), name: item.name, sort: state.folders.length }, "af");
        for (const line of item.sample) {
          const [method, path] = line.split(" ");
          put(state.requests, { ...newApiRequest(collection.id, folder.id), method, name: line, url: `{{base}}${path}`, sort: state.requests.length }, "ar");
        }
        if (item.scripts) {
          scripts.set(collection.id, "ask");
          collection.scripts = { preRequest: "", test: 'pm.test("No server error", () => pm.expect(pm.response.code).to.be.below(500));\n' };
        }
      }
      summary.requests += curl ? 1 : item.sample.length;
      if (!summary.collectionIds.includes(collection.id)) summary.collectionIds.push(collection.id);
    }
    changed(summary.collectionIds, summary.environmentIds.length > 0);
    return summary;
  }
  const write = (cmd: string, path: string) => (/denied/.test(path) ? fail("permissionDenied", path) : void written.push({ cmd, path }));
  const CHANGES: ApiSpecChange[] = [
    { operation: "GET /orders/{id}/tracking", name: "Track an order", kind: "added", requestId: null, fields: [], edited: [] },
    { operation: "GET /orders", name: "List orders", kind: "changed", requestId: "ar-orders", fields: ["query.limit", "query.cursor", "description"], edited: ["query.limit"] },
    { operation: "POST /orders", name: "Create an order", kind: "changed", requestId: "ar-create", fields: ["body"], edited: [] },
    { operation: "GET /customers/{id}/addresses", name: "List addresses", kind: "removed", requestId: "ar-address", fields: [], edited: [] },
  ];

  // Runner
  async function run(a: Args): Promise<ApiRunSummary> {
    const o = a.options as ApiRunOptions;
    const say = sender<ApiRunEvent>(a.channel);
    const all = inOrder(o.collectionId).filter((r) => r.kind === "http");
    const chosen = o.items.length ? o.items.flatMap((i) => { const ids = i.folder ? within(i.id) : null; return all.filter((r) => (ids ? r.folderId !== null && ids.has(r.folderId) : r.id === i.id)); }) : all;
    const iterations = Math.max(1, o.iterations);
    const summary: ApiRunSummary = { id: newId("run"), iterations, requests: 0, failedRequests: 0, passed: 0, failed: 0, skipped: 0, elapsedMs: 0, averageMs: 0, cancelled: false };
    say({ type: "started", total: chosen.length * iterations, iterations });
    const hostId = hostFor(o, o.collectionId);
    if (hostId) await connect(hostId);
    let stop = false;
    for (let iteration = 1; iteration <= iterations && !stop; iteration++) {
      for (const r of chosen) {
        if (cancelled(a.opId) || locked()) {
          summary.cancelled = true;
          stop = true;
          break;
        }
        say({ type: "running", iteration, requestId: r.id, name: r.name });
        await wait(Math.max(params.has("slow") ? 400 : 60, o.delayMs));
        const { result, elapsed } = perform(r, o.environmentId, hostId);
        say({ type: "step", step: { iteration, requestId: r.id, name: r.name, folder: pathOf(r.folderId), method: r.method, result } });
        const failed = result.tests.filter((t) => t.status === "failed").length;
        summary.requests++;
        summary.elapsedMs += elapsed;
        summary.passed += result.tests.filter((t) => t.status === "passed").length;
        summary.failed += failed;
        if (!result.response || result.scriptErrors.length) summary.failedRequests++;
        if (o.stopOnFailure && (failed || !result.response)) {
          stop = true;
          break;
        }
      }
    }
    summary.averageMs = summary.requests ? summary.elapsedMs / summary.requests : 0;
    runs.set(summary.id, summary);
    say({ type: "finished", summary });
    return summary;
  }

  const item = (ref: ApiItemRef): ApiFolder | ApiRequest => (ref.type === "folder" ? state.folders.find((f) => f.id === ref.id) : state.requests.find((r) => r.id === ref.id)) ?? fail("notFound", ref.id);
  function copyFolder(id: string, collectionId: string, parentId: string | null, name?: string): string {
    const source = state.folders.find((f) => f.id === id)!;
    const copy = put(state.folders, { ...clone(source), id: "", collectionId, parentId, name: name ?? source.name, sort: source.sort + 0.5 }, "af");
    for (const f of state.folders.filter((x) => x.parentId === id && x.id !== copy.id)) copyFolder(f.id, collectionId, copy.id);
    for (const r of state.requests.filter((x) => x.folderId === id)) put(state.requests, { ...clone(r), id: "", collectionId, folderId: copy.id }, "ar");
    return copy.id;
  }
  const link = (id: string, path: string | null) => {
    const collection = collectionOf(id);
    collection.link = path === null ? null : { path, error: null };
    localOf(id).linkPath = path;
    changed([id]);
    return collection;
  };

  const commands: Record<string, (a: Args) => unknown> = {
    api_collections: () => state.collections,
    api_collection_save: (a) => {
      const v = a.value as ApiCollection;
      const saved = put(state.collections, { ...v, variables: sealVariables(v.variables), auth: sealAuth(v.auth), clientCerts: v.clientCerts.map((c) => ({ ...c, passphrase: seal(c.passphrase) })) }, "a");
      changed([saved.id]);
      return saved;
    },
    api_collection_delete: (a) => {
      collectionOf(a.id);
      state.collections = state.collections.filter((c) => c.id !== a.id);
      state.folders = state.folders.filter((f) => f.collectionId !== a.id);
      state.requests = state.requests.filter((r) => r.collectionId !== a.id);
      state.environments = state.environments.filter((e) => e.collectionId !== a.id);
      changed([a.id], true);
    },
    api_collection_duplicate: (a) => {
      const source = collectionOf(a.id);
      const copy = put(state.collections, { ...clone(source), id: "", name: `${source.name} (copy)`, link: null }, "a");
      for (const f of state.folders.filter((x) => x.collectionId === a.id && !x.parentId)) copyFolder(f.id, copy.id, null);
      for (const r of state.requests.filter((x) => x.collectionId === a.id && !x.folderId)) put(state.requests, { ...clone(r), id: "", collectionId: copy.id }, "ar");
      changed([copy.id]);
      return copy;
    },
    api_tree: async (a) => (await wait(40), treeOf(a.collectionId)),
    api_folder_save: (a) => {
      const v = a.value as ApiFolder;
      const saved = put(state.folders, { ...v, sort: v.id ? v.sort : state.folders.length, variables: sealVariables(v.variables), auth: sealAuth(v.auth) }, "af");
      changed([saved.collectionId]);
      return saved;
    },
    api_request_get: (a): ApiRequestDoc => {
      const request = requestOf(a.id);
      return { request, revision: revisionOf(request), draft: localOf(a.collectionId).drafts[a.id] ?? null };
    },
    api_request_save: (a): ApiRequestDoc => {
      const v = a.value as ApiRequest;
      const existing = state.requests.find((r) => r.id === v.id);
      if (existing && a.revision !== null && a.revision !== revisionOf(existing)) fail("conflict", "the request changed since it was opened");
      const request = put(state.requests, { ...v, sort: existing ? v.sort : state.requests.length, auth: sealAuth(v.auth) }, "ar");
      delete localOf(request.collectionId).drafts[request.id];
      changed([request.collectionId]);
      return { request, revision: revisionOf(request), draft: null };
    },
    api_draft_set: (a) => {
      const { drafts } = localOf(a.collectionId);
      const before = a.id in drafts;
      if (a.draft) drafts[a.id] = a.draft;
      else delete drafts[a.id];
      if (before !== a.id in drafts) changed([a.collectionId]);
    },
    api_items_move: (a) => {
      const refs = a.items as ApiItemRef[];
      for (const ref of refs) if (ref.type === "folder" && a.folderId && within(ref.id).has(a.folderId)) fail("invalidInput", "a folder cannot go inside itself");
      const type = refs[0]?.type;
      const parentOf = (x: ApiFolder | ApiRequest) => ("parentId" in x ? x.parentId : x.folderId);
      const siblings: { id: string; sort: number }[] = (type === "folder" ? foldersOf(a.collectionId) : requestsOf(a.collectionId)).filter((x) => parentOf(x) === a.folderId && !refs.some((r) => r.id === x.id));
      const at = a.before ? siblings.findIndex((x) => x.id === a.before.id) : -1;
      siblings.splice(at < 0 ? siblings.length : at, 0, ...refs.filter((r) => r.type === type).map(item));
      for (const ref of refs) {
        const target = item(ref);
        if ("parentId" in target) target.parentId = a.folderId;
        else target.folderId = a.folderId;
      }
      siblings.forEach((x, i) => (x.sort = i));
      changed([a.collectionId]);
    },
    api_items_delete: (a) => {
      for (const ref of a.items as ApiItemRef[]) {
        const ids = ref.type === "folder" ? within(ref.id) : new Set<string>();
        state.folders = state.folders.filter((f) => !ids.has(f.id));
        state.requests = state.requests.filter((r) => r.id !== ref.id && !(r.folderId && ids.has(r.folderId)));
      }
      changed([a.collectionId]);
    },
    api_item_duplicate: (a): ApiItemRef => {
      const source = item(a.item);
      const name = `${source.name} (copy)`;
      const id = "parentId" in source ? copyFolder(source.id, source.collectionId, source.parentId, name) : put(state.requests, { ...clone(source), id: "", name, sort: source.sort + 0.5 }, "ar").id;
      changed([a.collectionId]);
      return { type: a.item.type, id };
    },
    api_search: (a): ApiSearchHit[] => {
      const words = (a.query as string).toLowerCase().split(/\s+/).filter(Boolean);
      return state.requests
        .filter((r) => words.every((w) => `${r.method} ${r.name} ${r.url} ${pathOf(r.folderId)}`.toLowerCase().includes(w)))
        .slice(0, a.limit)
        .map((r) => ({ collectionId: r.collectionId, collection: collectionOf(r.collectionId).name, folder: pathOf(r.folderId), request: metaOf(r) }));
    },
    api_examples: (a) => state.examples.filter((x) => x.requestId === a.requestId).sort(bySort),
    api_example_save: (a) => {
      const saved = put(state.examples, a.value as ApiExample, "ax");
      changed([saved.collectionId]);
      return saved;
    },
    api_example_delete: (a) => {
      state.examples = state.examples.filter((x) => x.id !== a.id);
      changed([a.collectionId]);
    },
    api_environments: (a) => state.environments.filter((e) => a.collectionId === null || e.collectionId === null || e.collectionId === a.collectionId),
    api_environment_save: (a) => {
      const v = a.value as ApiEnvironment;
      const saved = put(state.environments, { ...v, sort: v.id ? v.sort : state.environments.length, variables: sealVariables(v.variables) }, "e");
      changed([], true);
      return saved;
    },
    api_environment_delete: (a) => {
      if (a.id === "globals") fail("invalidInput", "the globals cannot be deleted");
      state.environments = state.environments.filter((e) => e.id !== a.id);
      for (const l of state.locals.values()) if (l.environmentId === a.id) l.environmentId = null;
      changed([], true);
    },
    api_local_get: (a) => localOf(a.collectionId),
    api_environment_select: (a) => void (localOf(a.collectionId).environmentId = a.environmentId),
    api_local_value_set: (a) => {
      const { values } = localOf(a.collectionId);
      const own = (values[a.scope] ??= {});
      if (a.value) own[a.key] = a.secret ? seal(a.value) : a.value;
      else delete own[a.key];
    },
    api_variables: (a) => variables(a.collectionId, a.folderId, a.environmentId),
    api_scripts: (a): ApiScriptText[] => {
      const c = collectionOf(a.collectionId);
      const of = (place: string, s: ApiScripts): ApiScriptText[] => [...(s.preRequest.trim() ? [{ place, stage: "preRequest" as const, source: s.preRequest }] : []), ...(s.test.trim() ? [{ place, stage: "test" as const, source: s.test }] : [])];
      return [...of("", c.scripts), ...foldersOf(c.id).flatMap((f) => of(pathOf(f.id), f.scripts)), ...inOrder(c.id).flatMap((r) => of([pathOf(r.folderId), r.name].filter(Boolean).join(" / "), r.scripts))];
    },
    api_files_allow: () => null,
    api_scripts_allow: (a) => (scripts.set(a.collectionId, a.allow ? "allowed" : "refused"), changed([a.collectionId])),

    api_send: apiSend,
    api_response_text: (a): ApiBodyText => {
      const { body, response } = responses.get(a.responseId) ?? fail("notFound", "the response is no longer in memory");
      let text = body;
      if (a.filter) {
        const key = /^\$\.?([\w.[\]*]*)$/.exec(a.filter)?.[1];
        if (key === undefined) return fail("invalidInput", `not a valid JSONPath: ${a.filter}`);
        let found: unknown[] = [JSON.parse(body)];
        for (const part of key.split(/[.[\]]+/).filter(Boolean)) found = found.flatMap((v) => (typeof v !== "object" || v === null ? [] : part === "*" ? Object.values(v) : part in v ? [(v as Args)[part]] : []));
        text = json(key.includes("*") ? found : (found[0] ?? []));
      } else if (!a.pretty && response.language === "json") text = body.replaceAll(/\n\s*/g, "");
      return { text: text.slice(0, a.limit), language: response.language, truncated: text.length > a.limit };
    },
    api_response_bytes: (a) => new TextEncoder().encode((responses.get(a.responseId) ?? fail("notFound")).body).buffer,
    api_response_save: (a) => write("api_response_save", a.path),
    api_response_close: (a) => void responses.delete(a.responseId),
    api_preview_open: () => undefined,
    api_certificate_trust: (a) => {
      const { trustedCerts } = localOf(a.collectionId);
      if (a.fingerprint) trustedCerts[a.address] = a.fingerprint;
      else delete trustedCerts[a.address];
      changed([a.collectionId]);
    },
    api_oauth2_token: async (a): Promise<ApiAuth> => {
      const { auth } = (a.call as ApiCall).request;
      const device = auth.params.grant_type?.value === "device_code";
      if (device) emit("api:device-code", { opId: a.opId, userCode: "WDJB-MJHT", verificationUrl: "https://login.example.com/device", expiresAt: Date.now() + 600_000 });
      for (let i = 0; i < (device ? 25 : 4); i++) {
        await wait(100);
        if (cancelled(a.opId)) fail("cancelled");
      }
      return { ...auth, params: { ...auth.params, accessToken: { value: "", secretId: newId("s"), credential: null } } };
    },
    api_stream_open: openStream,
    api_stream_send: (a) => {
      const s = streams.get(a.streamId) ?? fail("notFound", "the conversation is closed");
      s.emit({ type: "message", message: { direction: "sent", at: Date.now(), data: a.data, binary: a.binary, size: a.data.length } });
      setTimeout(() => streams.has(a.streamId) && s.emit({ type: "message", message: { direction: "received", at: Date.now(), data: a.data, binary: a.binary, size: a.data.length } }), 60);
    },
    api_stream_close: (a) => {
      const s = streams.get(a.streamId);
      if (!s || (a.finish && !s.grpc)) return;
      streams.delete(a.streamId);
      s.emit({ type: "closed", code: s.grpc ? 0 : 1000, reason: s.grpc ? "OK" : "", headers: [] });
    },
    api_grpc_services: async () => (await wait(200), GRPC),

    api_history: (a) => history.map((h) => h.item).filter((h) => (!a.collectionId || h.collectionId === a.collectionId) && `${h.method} ${h.name} ${h.url} ${h.status}`.toLowerCase().includes((a.search as string).toLowerCase())).slice(0, a.limit),
    api_history_get: (a) => history.find((h) => h.item.id === a.id) ?? fail("notFound"),
    api_history_clear: (a) => void history.splice(0, history.length, ...history.filter((h) => a.collectionId && h.item.collectionId !== a.collectionId)),
    api_cookies: (a) => state.cookies.get(a.collectionId) ?? [],
    api_cookie_set: (a) => {
      const same = (c: ApiCookie) => c.name === a.cookie.name && c.domain === a.cookie.domain && c.path === a.cookie.path;
      state.cookies.set(a.collectionId, [...(state.cookies.get(a.collectionId) ?? []).filter((c) => !same(c)), a.cookie]);
    },
    api_cookie_delete: (a) => void state.cookies.set(a.collectionId, a.cookie ? (state.cookies.get(a.collectionId) ?? []).filter((c) => !(c.name === a.cookie.name && c.domain === a.cookie.domain && c.path === a.cookie.path)) : []),

    api_code_targets: () => [
      { id: "curl", name: "cURL", language: "shell" }, { id: "javascript-fetch", name: "JavaScript (fetch)", language: "javascript" }, { id: "python-requests", name: "Python (requests)", language: "python" }, { id: "go-http", name: "Go (net/http)", language: "go" },
      { id: "rust-reqwest", name: "Rust (reqwest)", language: "rust" }, { id: "php-curl", name: "PHP (cURL)", language: "php" }, { id: "csharp-httpclient", name: "C# (HttpClient)", language: "csharp" }, { id: "java-httpclient", name: "Java (HttpClient)", language: "java" }, { id: "powershell", name: "PowerShell", language: "powershell" },
    ],
    api_code: (a) => {
      const { request: r, environmentId } = a.call as ApiCall;
      const { sent } = send({ request: r, variables: variables(r.collectionId, r.folderId, environmentId), scripts: [], allowed: true, viaHost: false, trusted: {} }, "code").result;
      const headers = sent.headers.filter((h) => !["Host", "User-Agent"].includes(h.name)).map((h) => (a.secrets && h.value === "***" ? { ...h, value: "Bearer example-token" } : h));
      if (a.target === "curl") return [`curl -X ${sent.method} '${sent.url}'`, ...headers.map((h) => `  -H '${h.name}: ${h.value}'`), ...(sent.body ? [`  --data '${sent.body}'`] : [])].join(" \\\n");
      if (a.target === "python-requests") return `import requests\n\nresponse = requests.request(\n    "${sent.method}",\n    "${sent.url}",\n    headers=${json(Object.fromEntries(headers.map((h) => [h.name, h.value])))},\n)\nprint(response.text)`;
      return `const response = await fetch("${sent.url}", ${json({ method: sent.method, headers: Object.fromEntries(headers.map((h) => [h.name, h.value])), ...(sent.body ? { body: sent.body } : {}) })});\nconsole.log(await response.text());`;
    },
    api_parse_curl: (a) => parseCurl(a.text),

    api_import_preview: async (a): Promise<ApiImportPreview> => (await wait(200), { items: itemsOf(a.source, a.options) }),
    api_import: async (a) => (await wait(300), runImport(a.source, a.options, a.ids)),
    api_export: async (a): Promise<ApiExportSummary> => {
      await wait(250);
      const o = a.options as ApiExportOptions;
      write("api_export", a.path);
      return { files: [a.path, ...o.environmentIds.map((id) => a.path.replace(/[^\\/]*$/, `${state.environments.find((e) => e.id === id)?.name}.postman_environment.json`))], notes: [...(o.secrets ? [] : [{ level: "skipped" as const, code: "secretLeftOut" as const, place: "Staging", detail: "token" }]), ...(o.format.startsWith("openapi") ? [{ level: "lossy" as const, code: "inferredSchema" as const, place: "Orders / Create an order", detail: "body" }] : [])] };
    },
    api_environment_export: (a): ApiExportSummary => (write("api_environment_export", a.path), { files: [a.path], notes: a.secrets ? [] : [{ level: "skipped", code: "secretLeftOut", place: "", detail: "token" }] }),
    api_spec_compare: async (a) => {
      await wait(250);
      if (a.collectionId !== "a-shop" && !a.source) return fail("notFound", "the collection did not come from a specification");
      return CHANGES;
    },
    api_spec_apply: (a): ApiImportSummary => {
      const choices = a.choices as { operation: string }[];
      if (choices.some((c) => c.operation === "GET /orders/{id}/tracking")) put(state.requests, { ...newApiRequest(a.collectionId, "af-orders"), name: "Track an order", url: "{{base}}/{{apiVersion}}/orders/:id/tracking", sort: 50 }, "ar");
      if (choices.some((c) => c.operation.includes("addresses"))) state.requests = state.requests.filter((r) => r.id !== "ar-address");
      changed([a.collectionId]);
      return { collectionIds: [a.collectionId], environmentIds: [], requests: choices.length, notes: [] };
    },

    api_link_create: (a) => (/full/i.test(a.path) ? fail("alreadyExists", a.path, "folderNotEmpty") : link(a.collectionId, a.path)),
    api_link_open: (a) => {
      const saved = put(state.collections, { ...newApiCollection(), name: a.path.split(/[\\/]/).pop()!, link: { path: a.path, error: null } }, "a");
      put(state.requests, { ...newApiRequest(saved.id), name: "Status", url: "http://localhost:3000/health" }, "ar");
      changed([saved.id]);
      return saved;
    },
    api_link_detach: (a) => link(a.collectionId, null),
    api_link_locate: (a) => link(a.collectionId, a.path),

    api_run: run,
    api_run_report: (a) => (runs.has(a.runId) ? write("api_run_report", a.path) : fail("notFound", a.runId)),
  };

  // Something to look at in the history, as if sent earlier.
  if (!params.has("empty"))
    for (const [id, minutes] of [["ar-login", 95], ["ar-orders", 64], ["ar-cancel", 41], ["ar-create", 12]] as const) {
      perform(requestOf(id), "e-staging", "");
      if (history[0]) history[0].item.at = now - minutes * 60_000;
    }

  return {
    /** `undefined` when the command is not of the API client. */
    run(cmd: string, args: Args): Promise<{ value: unknown }> | undefined {
      const command = commands[cmd];
      if (!command) return undefined;
      return (async () => {
        if (locked() && cmd !== "api_run") fail("vaultLocked");
        // As JSON, like the real IPC: forms send reactive objects.
        const { channel, ...rest } = args;
        const value = await command({ ...clone(rest), channel });
        return { value: value instanceof ArrayBuffer ? value : structuredClone(value) };
      })();
    },
    /** `__mock.api`: what the smoke test does behind the interface. */
    control: {
      request: (id: string) => clone(requestOf(id)),
      draft: (id: string) => clone(localOf(requestOf(id).collectionId).drafts[id] ?? null),
      collections: () => clone(state.collections),
      environments: () => clone(state.environments),
      history: () => history.map((h) => clone(h.item)),
      written: () => clone(written),
      /** An edit made in the folder or on another device. */
      remoteEdit(id: string, patch: Partial<ApiRequest>) {
        const r = requestOf(id);
        Object.assign(r, patch);
        changed([r.collectionId]);
      },
      /** The folder of a linked collection vanished. */
      linkGone(id: string) {
        const { link: at } = collectionOf(id);
        if (at) at.error = { code: "notFound", message: at.path, detail: null };
        changed([id]);
      },
    },
  };
}
