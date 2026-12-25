const host = require("hostdeck:host");
const { Cookie, Url } = require("postman-collection");
const { cookies } = require("http");
const { replace } = require("variables");

function address(url, method) {
  const text = Url.isUrl(url) ? url.toString(true) : url;
  if (!text || typeof text !== "string") throw new TypeError(`CookieJar.${method}() requires a valid url`);
  return replace(text);
}
const name = (value, method) => {
  if (typeof value !== "string") throw new TypeError(`CookieJar.${method}() requires cookie name to be a string`);
  return value;
};
const ask = (call) => host.call({ cookies: call });

/** Milliseconds since 1970, or nothing in a session cookie. */
function expiry({ expires, maxAge }) {
  if (maxAge !== undefined && maxAge !== null && Number.isFinite(Number(maxAge))) return Math.round(host.now() + Number(maxAge) * 1000);
  if (expires === undefined || expires === null || expires === "Infinity" || expires === false) return null;
  const time = typeof expires === "number" ? expires : new Date(expires).getTime();
  return Number.isFinite(time) ? Math.round(time) : null;
}
function cookie(first, value) {
  let made;
  if (typeof first === "string" && value !== undefined && value !== null) made = { name: first, value };
  else if (typeof first === "string") made = Cookie.parse(first);
  else if (first && typeof first === "object") made = first;
  else throw new TypeError("CookieJar.set() requires a valid set cookie arguments");
  const key = made.name ?? made.key;
  if (key === undefined || key === "") throw new TypeError("CookieJar.set() requires a cookie with a name");
  const sameSite = made.sameSite ?? made.extensions?.find?.((e) => String(e.key).toLowerCase() === "samesite")?.value;
  return {
    name: String(key),
    value: String(made.value ?? ""),
    domain: made.domain ? String(made.domain) : "",
    path: made.path ? String(made.path) : "",
    expires: expiry(made),
    secure: Boolean(made.secure),
    httpOnly: Boolean(made.httpOnly),
    sameSite: sameSite ? String(sameSite) : null,
    hostOnly: !made.domain,
  };
}

/** With a callback, `(error, result)`; without it, a promise. */
function either(run, callback) {
  if (callback !== undefined && typeof callback !== "function") throw new TypeError("callback needs to be a function");
  const promise = (async () => run())();
  if (!callback) return promise;
  promise.then(
    (result) => callback(null, result),
    (error) => callback(error),
  ).catch(host.report);
  return undefined;
}

const jar = {
  get: (url, key, callback) =>
    either(async () => {
      const list = await ask({ op: "list", url: address(url, "get") });
      name(key, "get");
      const found = list.find((c) => c.name === key);
      return found ? cookies([found]).idx(0).valueOf() : null;
    }, callback),
  getAll(url, options, callback) {
    return either(async () => cookies(await ask({ op: "list", url: address(url, "getAll") })), typeof options === "function" ? options : callback);
  },
  set(url, first, value, callback) {
    if (typeof value === "function" && !callback) return jar.set(url, first, undefined, value);
    return either(async () => {
      const made = cookie(first, value);
      await ask({ op: "set", url: address(url, "set"), cookie: made });
      return cookies([made]).idx(0);
    }, callback);
  },
  unset: (url, key, callback) => either(async () => void (await ask({ op: "unset", url: address(url, "unset"), name: name(key, "unset") })), callback),
  clear: (url, callback) => either(async () => void (await ask({ op: "clear", url: address(url, "clear") })), callback),
};

/** Those of the address of the request, read when the script looks at them. */
exports.list = () => {
  const { url } = require("pm").api.request;
  const target = url.toString(true);
  const list = cookies(target ? host.ask({ cookies: { op: "list", url: replace(target) } }) : []);
  Object.defineProperty(list, "jar", { value: () => jar });
  return list;
};
