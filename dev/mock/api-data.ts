/** Collections of the simulator. The addresses are examples: nothing is sent. */
import type { ApiCollection } from "@/ipc/bindings/ApiCollection";
import type { ApiCookie } from "@/ipc/bindings/ApiCookie";
import type { ApiEnvironment } from "@/ipc/bindings/ApiEnvironment";
import type { ApiExample } from "@/ipc/bindings/ApiExample";
import type { ApiFileProblem } from "@/ipc/bindings/ApiFileProblem";
import type { ApiFolder } from "@/ipc/bindings/ApiFolder";
import type { ApiLocal } from "@/ipc/bindings/ApiLocal";
import type { ApiParam } from "@/ipc/bindings/ApiParam";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import type { ApiVariable } from "@/ipc/bindings/ApiVariable";
import { newApiAuth, newApiCollection, newApiEnvironment, newApiFolder, newApiRequest, newApiValue, newApiVariable } from "@/lib/api/collections/defaults";
import { now } from "./data";

export interface ApiState {
  collections: ApiCollection[];
  folders: ApiFolder[];
  requests: ApiRequest[];
  examples: ApiExample[];
  environments: ApiEnvironment[];
  locals: Map<string, ApiLocal>;
  cookies: Map<string, ApiCookie[]>;
  problems: Map<string, ApiFileProblem[]>;
}

const DAY = 86_400_000;
export const param = (key: string, value: string, patch: Partial<ApiParam> = {}): ApiParam => ({ key, value, enabled: true, description: "", ...patch });
const variable = (key: string, value: string, patch: Partial<ApiVariable> = {}): ApiVariable => ({ ...newApiVariable(key, value), ...patch });
const secret = (key: string, secretId: string, description = ""): ApiVariable => ({ ...newApiVariable(key), secret: true, description, value: { ...newApiValue(), secretId } });
export const newLocal = (id: string): ApiLocal => ({ id, environmentId: null, values: {}, allowedScripts: null, linkPath: null, linkGroupId: null, link: null, drafts: {}, trustedCerts: {} });
export const json = (value: unknown) => JSON.stringify(value, null, 2);

const ORDER_TESTS = `pm.test("Status is 200", () => {
  pm.response.to.have.status(200);
});

pm.test("Every order has an id", () => {
  const { orders } = pm.response.json();
  orders.forEach((order) => pm.expect(order).to.have.property("id"));
});

pm.test("Answers in less than 500 ms", () => {
  pm.expect(pm.response.responseTime).to.be.below(500);
});
`;

export function apiSamples(empty: boolean): ApiState {
  const state: ApiState = { collections: [], folders: [], requests: [], examples: [], environments: [{ ...newApiEnvironment(), id: "globals", name: "Globals", global: true }], locals: new Map(), cookies: new Map(), problems: new Map() };
  if (empty) return state;
  const folder = (id: string, collectionId: string, name: string, patch: Partial<ApiFolder> = {}) => state.folders.push({ ...newApiFolder(collectionId), id, name, sort: state.folders.length, ...patch });
  const request = (id: string, collectionId: string, folderId: string | null, method: string, name: string, url: string, patch: Partial<ApiRequest> = {}) =>
    state.requests.push({ ...newApiRequest(collectionId, folderId), id, method, name, url, sort: state.requests.length, ...patch });
  const body = (raw: string): ApiRequest["body"] => ({ ...newApiRequest("").body, mode: "raw", language: "json", raw });

  state.collections.push(
    {
      ...newApiCollection("g-a-shop"), id: "a-shop", name: "Shop API", color: "blue", favorite: true,
      description: "Orders, customers and sessions of the online shop.\n\nSee the [guide](https://docs.example.com/shop).",
      variables: [variable("apiVersion", "v2", { description: "Prefix of every address" }), variable("pageSize", "20")],
      auth: { ...newApiAuth("bearer"), params: { token: newApiValue("{{token}}") } },
      scripts: { preRequest: 'pm.request.headers.upsert({ key: "X-Request-Id", value: pm.variables.replaceIn("{{$guid}}") });\n', test: "" },
    },
    {
      ...newApiCollection("g-a-shop"), id: "a-pay", name: "Payments", environment: "production", hostId: "h-web1", color: "pink",
      variables: [variable("base", "https://localhost:8443")],
      auth: { ...newApiAuth("apiKey"), params: { key: newApiValue("X-Api-Key"), in: newApiValue("header"), value: { ...newApiValue(), credential: { credentialId: "k-pay", fieldId: null } } } },
      scripts: { preRequest: 'const at = Date.now().toString();\npm.variables.set("at", at);\n', test: 'pm.test("No server error", () => pm.expect(pm.response.code).to.be.below(500));\n' },
    },
    { ...newApiCollection("g-a-int"), id: "a-int", name: "Internal services", hostId: "h-mon", variables: [variable("base", "http://localhost:4000")] },
    { ...newApiCollection("g-a-int"), id: "a-cat", name: "Catalog", color: "green", environment: "dev", variables: [variable("base", "http://localhost:3333"), secret("catalogKey", "s-api-missing", "Value still to be filled in on this computer")], link: { path: "D:\\projects\\catalog\\api", error: null } },
  );

  state.environments.push(
    { ...newApiEnvironment(), id: "e-prod", name: "Production", environment: "production", sort: 2, variables: [variable("base", "https://api.shop.example.com"), secret("token", "s-api-prod", "Issued to the support team")] },
    { ...newApiEnvironment(), id: "e-staging", name: "Staging", environment: "staging", sort: 1, variables: [variable("base", "https://staging.shop.example.com/api"), secret("token", "s-api-staging"), variable("customerId", "4821"), variable("debug", "true", { enabled: false })] },
    { ...newApiEnvironment("a-shop"), id: "e-local", name: "Local", environment: "dev", sort: 0, variables: [variable("base", "http://localhost:8000/api"), variable("token", "dev-token")] },
  );
  state.environments[0].variables = [variable("team", "platform")];
  state.locals.set("a-shop", { ...newLocal("a-shop"), environmentId: "e-staging", values: { "e-staging": { customerId: newApiValue("5107") } } });
  state.locals.set("a-cat", { ...newLocal("a-cat"), linkPath: "D:\\projects\\catalog\\api", linkGroupId: "g-a-int" });

  folder("af-orders", "a-shop", "Orders", { description: "Everything about an order, from cart to delivery.", variables: [variable("status", "paid")] });
  folder("af-customers", "a-shop", "Customers");
  folder("af-addresses", "a-shop", "Addresses", { parentId: "af-customers" });
  folder("af-session", "a-shop", "Session", { auth: newApiAuth("none") });
  request("ar-orders", "a-shop", "af-orders", "GET", "List orders", "{{base}}/{{apiVersion}}/orders", {
    query: [param("status", "{{status}}", { description: "paid, shipped or cancelled" }), param("limit", "{{pageSize}}"), param("customer", "{{customerId}}", { enabled: false })],
    headers: [param("Accept", "application/json")],
    scripts: { preRequest: "", test: ORDER_TESTS },
  });
  request("ar-order", "a-shop", "af-orders", "GET", "Get an order", "{{base}}/{{apiVersion}}/orders/:id", { pathVars: [param("id", "9007199254740993", { description: "Id of the order" })], scripts: { preRequest: "", test: 'pm.test("Status is 200", () => pm.response.to.have.status(200));\n' } });
  request("ar-create", "a-shop", "af-orders", "POST", "Create an order", "{{base}}/{{apiVersion}}/orders", {
    headers: [param("Idempotency-Key", "{{$guid}}")],
    body: body(json({ customer: 4821, items: [{ sku: "TEA-250", quantity: 2 }, { sku: "MUG-01", quantity: 1 }], coupon: null })),
    scripts: { preRequest: 'console.log("creating an order");\n', test: 'pm.test("Created", () => pm.response.to.have.status(201));\npm.test("Has a location", () => pm.response.to.have.header("Location"));\npm.environment.set("lastOrder", pm.response.json().id);\n' },
  });
  request("ar-update", "a-shop", "af-orders", "PATCH", "Change the address", "{{base}}/{{apiVersion}}/orders/:id/address", { pathVars: [param("id", "9007199254740993")], body: body(json({ street: "Rua das Laranjeiras, 120", city: "Rio de Janeiro" })) });
  request("ar-cancel", "a-shop", "af-orders", "DELETE", "Cancel an order", "{{base}}/{{apiVersion}}/orders/:id", { pathVars: [param("id", "9007199254740993")], scripts: { preRequest: "", test: 'pm.test("Status is 200", () => pm.response.to.have.status(200));\n' } });
  request("ar-customers", "a-shop", "af-customers", "GET", "List customers", "{{base}}/{{apiVersion}}/customers", { query: [param("page", "1"), param("limit", "{{pageSize}}")] });
  request("ar-import", "a-shop", "af-customers", "POST", "Import customers", "{{base}}/{{apiVersion}}/customers/import", {
    body: { ...newApiRequest("").body, mode: "formData", form: [{ key: "file", value: "", file: true, files: ["C:\\Users\\alex\\customers.csv"], contentType: "text/csv", enabled: true, description: "" }, { key: "notify", value: "false", file: false, files: [], contentType: null, enabled: true, description: "" }] },
  });
  request("ar-address", "a-shop", "af-addresses", "GET", "List addresses", "{{base}}/{{apiVersion}}/customers/{{customerId}}/addresses");
  request("ar-login", "a-shop", "af-session", "POST", "Log in", "{{base}}/session", {
    body: { ...newApiRequest("").body, mode: "urlEncoded", urlEncoded: [param("user", "alex@example.com"), param("password", "{{password}}")] },
    scripts: { preRequest: "", test: 'pm.test("Has a token", () => {\n  pm.environment.set("token", pm.response.json().token);\n});\n' },
  });
  request("ar-health", "a-shop", null, "GET", "Health", "{{base}}/health", { auth: newApiAuth("none") });

  folder("af-charges", "a-pay", "Charges");
  request("ar-charges", "a-pay", "af-charges", "GET", "List charges", "{{base}}/charges");
  request("ar-refund", "a-pay", "af-charges", "POST", "Refund a charge", "{{base}}/charges/:charge/refund", { pathVars: [param("charge", "ch_example")], body: body(json({ amount: 1290, reason: "duplicate" })) });

  folder("af-graph", "a-int", "Search");
  folder("af-stream", "a-int", "Live");
  folder("af-broken", "a-int", "Out of reach");
  request("ar-graphql", "a-int", "af-graph", "POST", "Search products", "{{base}}/graphql", {
    body: { ...newApiRequest("").body, mode: "graphql", graphqlQuery: "query Products($text: String!, $first: Int = 10) {\n  products(text: $text, first: $first) {\n    id\n    name\n    price\n  }\n}", graphqlVariables: json({ text: "tea" }), graphqlOperation: "Products" },
  });
  request("ar-sse", "a-int", "af-stream", "GET", "Deploy events", "{{base}}/deploys/events", { headers: [param("Accept", "text/event-stream")] });
  request("ar-ws", "a-int", "af-stream", "GET", "Notifications", "ws://localhost:4000/notifications", { kind: "webSocket" });
  request("ar-grpc", "a-int", "af-stream", "POST", "Watch stock", "localhost:50051", { kind: "grpc", grpc: { ...newApiRequest("").grpc, service: "stock.v1.StockService", method: "Watch", message: json({ sku: "TEA-250" }), tls: false } });
  request("ar-cert", "a-int", "af-broken", "GET", "Self-signed certificate", "https://self-signed.internal.example.com/status");
  request("ar-timeout", "a-int", "af-broken", "GET", "Slow report", "{{base}}/slow-report", { settings: { ...newApiRequest("").settings, timeoutMs: 2000 } });
  request("ar-dns", "a-int", "af-broken", "GET", "Old address", "http://retired.internal.example.com/");

  folder("af-products", "a-cat", "Products");
  request("ar-products", "a-cat", "af-products", "GET", "List products", "{{base}}/products", { query: [param("category", "tea")] });
  request("ar-product", "a-cat", "af-products", "PUT", "Replace a product", "{{base}}/products/:sku", { pathVars: [param("sku", "TEA-250")], body: body(json({ name: "Green tea, 250 g", price: "18.90" })) });
  state.problems.set("a-cat", [{ path: "Products/Delete a product.request.yaml", message: "conflict marker left by a merge", line: 7 }]);

  state.examples.push(
    { id: "ax-orders", collectionId: "a-shop", requestId: "ar-orders", name: "Two paid orders", sort: 0, status: 200, statusText: "OK", headers: [param("Content-Type", "application/json")], body: json({ orders: [{ id: "9007199254740993", status: "paid" }, { id: "9007199254740994", status: "paid" }], total: 2 }), language: "json", extra: {} },
    { id: "ax-orders-401", collectionId: "a-shop", requestId: "ar-orders", name: "Expired token", sort: 1, status: 401, statusText: "Unauthorized", headers: [param("Content-Type", "application/json")], body: json({ error: "token_expired" }), language: "json", extra: {} },
  );
  state.cookies.set("a-shop", [
    { name: "session", value: "example-session", domain: "staging.shop.example.com", path: "/", expires: null, secure: true, httpOnly: true, sameSite: "Lax", hostOnly: true },
    { name: "locale", value: "pt-BR", domain: "shop.example.com", path: "/", expires: now + 300 * DAY, secure: false, httpOnly: false, sameSite: null, hostOnly: false },
  ]);
  return state;
}
