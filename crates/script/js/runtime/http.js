// Between the requests and responses of the app and those of the SDK.
const native = require("portopus:native");
const host = require("portopus:host");
const sdk = require("postman-collection");
const { expect } = require("expect");

const pair = ({ name, value }) => ({ key: name, value });
const text = (v) => (v === undefined || v === null ? "" : typeof v === "string" ? v : typeof v === "object" ? JSON.stringify(v) : String(v));
/** `list` is one of the SDK, or whatever the script put in its place. */
function pairs(list) {
  const items = sdk.PropertyList.isPropertyList(list) ? list.all() : Array.isArray(list) ? list : [];
  return items.filter((i) => i && !i.disabled && i.key !== undefined && i.key !== null && i.key !== "").map((i) => ({ name: String(i.key), value: text(i.value) }));
}

function assertions(object) {
  Object.defineProperty(object, "to", { configurable: true, get: () => expect(object).to });
  return object;
}

function body(source) {
  switch (source.mode) {
    case "raw":
      return { mode: "raw", raw: source.raw, options: { raw: { language: source.language || "text" } } };
    case "urlencoded":
      return { mode: "urlencoded", urlencoded: source.urlencoded.map(pair) };
    case "formdata":
      return { mode: "formdata", formdata: source.formdata.map((p) => ({ ...pair(p), type: "text" })) };
    case "graphql":
      return { mode: "graphql", graphql: { query: source.query, variables: source.variables } };
    case "file":
      return { mode: "file", file: {} };
    default:
      return undefined;
  }
}

function fromSdk(request) {
  const url = sdk.Url.isUrl(request.url) ? request.url : new sdk.Url(request.url ?? "");
  let content = request.body;
  if (content && !(content instanceof sdk.RequestBody)) content = new sdk.RequestBody(content);
  return {
    id: "",
    name: "",
    method: text(request.method || "GET").toUpperCase(),
    url: url.toString(),
    headers: pairs(request.headers),
    body: bodyFromSdk(content),
    auth: request.auth ? authFromSdk(request.auth) : null,
  };
}
function bodyFromSdk(content) {
  if (!content || content.disabled) return { mode: "none" };
  switch (content.mode) {
    case "raw":
      return { mode: "raw", raw: text(content.raw), language: text(content.options?.raw?.language) };
    case "urlencoded":
      return { mode: "urlencoded", urlencoded: pairs(content.urlencoded) };
    case "formdata":
      if (content.formdata.all?.().some((p) => p.type === "file" && !p.disabled)) return { mode: "file" };
      return { mode: "formdata", formdata: pairs(content.formdata) };
    case "graphql":
      return { mode: "graphql", query: text(content.graphql?.query), variables: text(content.graphql?.variables) };
    case "file":
      return { mode: "file" };
    default:
      return { mode: "none" };
  }
}
function authFromSdk(auth) {
  const type = auth.type;
  if (!type) return null;
  const list = auth[type];
  const parameters = sdk.PropertyList.isPropertyList(list) ? list.map((v) => ({ key: v.key, value: v.valueOf() ?? null })) : [];
  return { type, [type]: parameters };
}

/** The request of the script being run, and a function that gives it back with only what changed. */
exports.current = (source) => {
  const request = assertions(
    new sdk.Request({
      url: source.url,
      method: source.method,
      header: source.headers.map(pair),
      body: body(source.body),
      auth: source.auth ?? undefined,
    }),
  );
  request.name = undefined;
  const before = fromSdk(request);
  const result = () => {
    const after = fromSdk(request);
    const changed = { ...source };
    // What was not touched keeps the text the user wrote.
    for (const part of ["method", "url", "headers", "body", "auth"]) {
      if (JSON.stringify(after[part]) !== JSON.stringify(before[part])) changed[part] = after[part];
    }
    return changed;
  };
  return { request, result };
};

/** Argument of `pm.sendRequest`. */
exports.outgoing = (request) => {
  if (!request) throw new Error("pm.sendRequest: nothing to request");
  let source = request;
  if (!sdk.Request.isRequest(source)) {
    // The name of the member is `header`, and `headers` is a frequent mistake that would pass in silence.
    if (typeof source === "object" && source.headers && !source.header && !sdk.Url.isUrl(source)) source = { ...source, header: source.headers };
    source = new sdk.Request(source);
  }
  const made = fromSdk(source);
  if (made.body.mode === "file") throw new Error("pm.sendRequest: a script cannot send files");
  if (!made.url) throw new Error("pm.sendRequest: the request has no address");
  return made;
};

const cookie = (c) => ({
  name: c.name,
  value: c.value,
  domain: c.domain || undefined,
  path: c.path || undefined,
  expires: c.expires === null || c.expires === undefined ? undefined : new Date(c.expires),
  secure: c.secure,
  httpOnly: c.httpOnly,
  hostOnly: c.hostOnly,
});
exports.cookies = (list) => new sdk.CookieList(null, list.map(cookie));

/** `source` comes from the native side, which keeps the body: most scripts only want its text. */
exports.response = ({ response, body: id, size }) => {
  const made = new sdk.Response({
    code: response.code,
    status: response.status || undefined,
    header: response.headers.map(pair),
    cookie: response.cookies.map(cookie),
    responseTime: response.responseTime,
    downloadedBytes: response.responseSize,
  });
  made.responseSize = size;
  let stream;
  let custom = false;
  Object.defineProperty(made, "stream", {
    configurable: true,
    enumerable: true,
    get: () => (stream ??= Buffer.from(native.body(id))),
    set(value) {
      stream = value;
      custom = true;
    },
  });
  const original = made.text;
  let decoded;
  Object.defineProperty(made, "text", {
    configurable: true,
    writable: true,
    value() {
      if (custom) return original.call(this);
      return (decoded ??= native.bodyText(id, this.contentInfo().charset));
    },
  });
  return assertions(made);
};
