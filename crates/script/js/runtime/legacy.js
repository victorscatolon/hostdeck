// The API from before `pm`, still common in old collections.
const host = require("portopus:host");
const { config } = host;
const { api: pm, strict } = require("pm");

/** Copy of a scope as a plain object; secrets are only asked for when read. */
function plain(scope) {
  const object = {};
  scope.values.each((variable) => {
    Object.defineProperty(object, variable.key, {
      configurable: true,
      enumerable: true,
      get: () => variable.valueOf(),
      set: (value) => Object.defineProperty(object, variable.key, { value, writable: true, configurable: true, enumerable: true }),
    });
  });
  return object;
}

/** Name in a form more than once: a list with its values. */
function form(list) {
  const object = {};
  list.each(({ key, value, disabled }) => {
    if (disabled) return;
    if (Object.hasOwn(object, key)) object[key] = [].concat(object[key], value);
    else object[key] = value;
  });
  return object;
}
function request() {
  const { request: source, info } = pm;
  const { body } = source;
  const content = body && !body.isEmpty() ? body[body.mode] : undefined;
  return {
    id: info.requestId,
    name: info.requestName,
    description: undefined,
    headers: source.headers.toObject(true, false, true, true),
    method: source.method,
    url: source.url.toString(),
    data: content?.each ? form(content) : body?.mode === "raw" && content ? content : {},
  };
}

function xml2Json(text) {
  let result = {};
  const options = { explicitArray: false, async: false, trim: true, mergeAttrs: false };
  require("xml2js").parseString(text, options, (_, parsed) => {
    result = parsed;
  });
  return result;
}

const flat = (value) => (value === false || value ? String(value) : value);

exports.install = (define, lazy) => {
  define("tests", {});
  define("iteration", config.info.iteration);
  define("xml2Json", xml2Json);
  lazy("data", () => config.data);
  lazy("request", request);
  lazy("_", () => require("lodash3"));
  lazy("CryptoJS", () => require("crypto-js"));
  lazy("cheerio", () => require("cheerio"));
  lazy("tv4", () => require("tv4"));

  /** Changes here do not reach the variables, but `postman.set...` does reach these copies. */
  const copies = {};
  for (const name of ["environment", "globals"]) lazy(name, () => (copies[name] = plain(pm[name])));
  const variables = (name, label) => ({
    [`set${label}Variable`](key, value) {
      if (copies[name]) copies[name][key] = flat(value);
      pm[name].set(key, flat(value));
    },
    [`get${label}Variable`]: (key) => pm[name].get(key),
    [`clear${label}Variable`](key) {
      if (copies[name]) delete copies[name][key];
      pm[name].unset(key);
    },
    [`clear${label}Variables`]() {
      for (const key of Object.keys(copies[name] ?? {})) delete copies[name][key];
      pm[name].clear();
    },
  });
  const postman = {
    ...variables("environment", "Environment"),
    ...variables("globals", "Global"),
    setNextRequest: (name) => pm.execution.setNextRequest(name),
  };

  if (config.response) {
    postman.getResponseHeader = (name) => pm.response.headers.one(name)?.value;
    postman.getResponseCookie = (name) => pm.cookies.one(String(name));
    lazy("responseBody", () => pm.response.text());
    lazy("responseCode", () => ({ ...pm.response.details() }));
    lazy("responseTime", () => pm.response.responseTime);
    lazy("responseCookies", () => pm.cookies);
    lazy("responseHeaders", () => {
      const object = {};
      pm.response.headers.each((h) => h && !h.disabled && (object[h.key] = h.value));
      return object;
    });
  }
  define("postman", strict("postman", postman));
};

exports.finish = () => {
  const { tests } = globalThis;
  if (!tests || typeof tests !== "object") return;
  const { record } = require("tests");
  for (const [name, value] of Object.entries(tests)) {
    if (value) record(name, "passed");
    else record(name, "failed", `expected ${String(value)} to be truthy`);
  }
};
