/*
 * Builds the globals of a script and answers the native loop. Each file here is the body of a CommonJS module, except
 * this one, which receives (native, config).
 */
"use strict";
/** Half a character is valid in JavaScript, but the other side does not take it. */
const write = JSON.stringify;
const stringify = (value) => {
  const json = write(value);
  return json.includes("\\ud") ? json.replace(/\\(?:u(d[89a-f][0-9a-f]{2})|.)/g, (all, half) => (half ? "\\ufffd" : all)) : json;
};
const now = Date.now;
const cache = new Map();

/** Module of ours or library, for the code that comes with the app. */
function internal(name) {
  if (name === "hostdeck:native") return native;
  if (name === "hostdeck:host") return host;
  let module = cache.get(name);
  if (!module) {
    module = { exports: {} };
    cache.set(name, module);
    const process = name === "process" ? undefined : internal("process");
    native.load(name).call(module.exports, internal, module, module.exports, process, globalThis);
  }
  return module.exports;
}

const waiting = new Map();
let error;

/** What our modules share. */
const host = {
  config,
  now,
  /** One event for the app: `{ test: {...} }`, `{ log: {...} }`... */
  say: (event) => native.say(stringify(event)),
  /** Asks the app and blocks until the answer. */
  ask: (call) => native.ask(stringify(call)),
  /** Asks the app without blocking. */
  call: (call) =>
    new Promise((resolve, reject) => {
      waiting.set(native.call(stringify(call)), { resolve, reject });
    }),
  /** An error that no code of the script handled. The first one is the result; the others go to the console. */
  report(reason) {
    const { message, stack } = internal("inspect").describe(reason);
    if (!error) error = [message, stack];
    else host.say({ log: { level: "error", text: message, at: now() } });
  },
  /** Bytes as the native side takes them: one per character. */
  bytes(data) {
    if (typeof data === "string") return data;
    const view = data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    let text = "";
    for (let i = 0; i < view.length; i += 8192) text += String.fromCharCode.apply(null, view.subarray(i, i + 8192));
    return text;
  },
};

function define(name, value) {
  Object.defineProperty(globalThis, name, { value, writable: true, configurable: true });
}
/** Only built when the script reads it; assigning replaces it. */
function lazy(name, get) {
  Object.defineProperty(globalThis, name, {
    configurable: true,
    get() {
      const value = get();
      define(name, value);
      return value;
    },
    set: (value) => define(name, value),
  });
}

/** Names scripts can `require`. */
const PUBLIC = [
  "ajv", "assert", "buffer", "chai", "cheerio", "crypto-js", "csv-parse/lib/sync", "events", "lodash", "moment", "path",
  "postman-collection", "punycode", "querystring", "stream", "string_decoder", "tv4", "url", "util", "uuid", "xml2js",
];
function require(name) {
  const id = String(name).replace(/^node:/, "");
  if (PUBLIC.includes(id)) return internal(id);
  if (id === "timers") return { ...internal("timers").api };
  if (id === "atob" || id === "btoa") return globalThis[id];
  if (/^(npm|jsr):/.test(id) || id.startsWith("@")) {
    throw new Error(`require("${id}"): packages from a registry or from Postman's library are not supported`);
  }
  throw new Error(`Cannot find module '${id}'. Available: ${PUBLIC.join(", ")}, atob, btoa, timers`);
}

const timers = internal("timers");
for (const [name, value] of Object.entries(timers.api)) define(name, value);
define("console", internal("console"));
define("require", require);
define("global", globalThis);
lazy("Buffer", () => internal("buffer").Buffer);
internal("web").install(define, lazy);
for (const name of ["crypto", "Crypto", "CryptoKey", "SubtleCrypto"]) lazy(name, () => internal("crypto")[name]);
const pm = internal("pm");
define("pm", pm.api);
internal("legacy").install(define, lazy);

const rejections = new Map();
let finished = false;

return {
  start(script) {
    script.call(globalThis).then(
      () => {
        finished = true;
      },
      (reason) => {
        finished = true;
        host.report(reason);
      },
    );
  },
  rejected(promise, reason, handled) {
    if (handled) rejections.delete(promise);
    else rejections.set(promise, reason);
  },
  /** Called when no promise has anything to do: the rejections left have nobody to handle them. */
  settle() {
    if (!rejections.size) return;
    const reasons = [...rejections.values()];
    rejections.clear();
    reasons.forEach(host.report);
  },
  deliver(id, message, value) {
    const call = waiting.get(id);
    waiting.delete(id);
    if (!call) return;
    if (message === undefined || message === null) call.resolve(value);
    else call.reject(new Error(message));
  },
  next: timers.next,
  fire: timers.fire,
  finish() {
    internal("tests").finish();
    internal("legacy").finish();
    if (!finished && !error) error = ["the script waits for a promise that never settles", ""];
  },
  error: () => error,
  request: () => stringify(pm.request()),
};
