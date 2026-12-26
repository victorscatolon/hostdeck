// The part of the web platform that scripts expect and the engine does not have.
const native = require("portopus:native");
const host = require("portopus:host");

const plus = (s) => s.replace(/\+/g, " ");
const unescape = (s) => native.decode(s.replace(/%([0-9a-f]{2})/gi, (_, h) => String.fromCharCode(parseInt(h, 16))), "utf-8");
/** The text as bytes, one per character. */
const utf8 = (s) => host.bytes(native.encode(String(s)));
const escape = (s) =>
  utf8(s).replace(/[^A-Za-z0-9*\-._]/g, (c) => (c === " " ? "+" : `%${c.charCodeAt(0).toString(16).toUpperCase().padStart(2, "0")}`));

/** Joins the parameters to an address: each change on one side reaches the other. */
let bind;
class URLSearchParams {
  #list = [];
  #changed = () => {};
  constructor(init = "") {
    if (init !== null && typeof init === "object") {
      const pairs = typeof init[Symbol.iterator] === "function" ? init : Object.entries(init);
      for (const pair of pairs) {
        const [name, value, ...rest] = pair;
        if (value === undefined || rest.length) throw new TypeError("Each query pair must be an iterable [name, value] tuple");
        this.#list.push([String(name), String(value)]);
      }
    } else {
      this.#parse(String(init));
    }
  }
  #parse(text) {
    this.#list = text
      .replace(/^\?/, "")
      .split("&")
      .filter(Boolean)
      .map((part) => {
        const at = part.indexOf("=");
        const [name, value] = at < 0 ? [part, ""] : [part.slice(0, at), part.slice(at + 1)];
        return [unescape(utf8(plus(name))), unescape(utf8(plus(value)))];
      });
  }
  static {
    bind = (search, changed) => {
      const params = new URLSearchParams(search);
      params.#changed = changed;
      return { params, update: (text) => params.#parse(text) };
    };
  }
  get size() {
    return this.#list.length;
  }
  append(name, value) {
    this.#list.push([String(name), String(value)]);
    this.#changed();
  }
  delete(name, value) {
    this.#list = this.#list.filter(([n, v]) => n !== String(name) || (value !== undefined && v !== String(value)));
    this.#changed();
  }
  get(name) {
    return this.#list.find(([n]) => n === String(name))?.[1] ?? null;
  }
  getAll(name) {
    return this.#list.filter(([n]) => n === String(name)).map(([, v]) => v);
  }
  has(name, value) {
    return this.#list.some(([n, v]) => n === String(name) && (value === undefined || v === String(value)));
  }
  set(name, value) {
    const at = this.#list.findIndex(([n]) => n === String(name));
    if (at < 0) this.#list.push([String(name), String(value)]);
    else {
      this.#list[at] = [String(name), String(value)];
      this.#list = this.#list.filter(([n], i) => i <= at || n !== String(name));
    }
    this.#changed();
  }
  sort() {
    this.#list.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    this.#changed();
  }
  forEach(f, self) {
    for (const [name, value] of this) f.call(self, value, name, this);
  }
  *entries() {
    for (const [name, value] of this.#list) yield [name, value];
  }
  *keys() {
    for (const [name] of this.#list) yield name;
  }
  *values() {
    for (const [, value] of this.#list) yield value;
  }
  [Symbol.iterator]() {
    return this.entries();
  }
  toString() {
    return this.#list.map(([name, value]) => `${escape(name)}=${escape(value)}`).join("&");
  }
}

const PARTS = ["href", "origin", "protocol", "username", "password", "host", "hostname", "port", "pathname", "search", "hash"];
class URL {
  #parts;
  #query;
  constructor(url, base) {
    this.#parts = native.url(String(url), base === undefined ? undefined : String(base));
    if (!this.#parts) {
      const error = new TypeError("Invalid URL");
      error.code = "ERR_INVALID_URL";
      throw error;
    }
    this.#query = bind(this.search, () => {
      this.#parts = native.urlSet(this.href, "search", this.#query.params.toString()) ?? this.#parts;
    });
  }
  static canParse(url, base) {
    return Boolean(native.url(String(url), base === undefined ? undefined : String(base)));
  }
  static {
    PARTS.forEach((name, at) => {
      const accessor = {
        configurable: true,
        enumerable: true,
        get() {
          return this.#parts[at];
        },
      };
      if (name !== "origin") {
        accessor.set = function (value) {
          const parts = native.urlSet(this.href, name, String(value));
          if (parts) this.#parts = parts;
          else if (name === "href") throw new TypeError("Invalid URL");
          if (name === "href" || name === "search") this.#query.update(this.search);
        };
      }
      Object.defineProperty(this.prototype, name, accessor);
    });
  }
  get searchParams() {
    return this.#query.params;
  }
  toString() {
    return this.href;
  }
  toJSON() {
    return this.href;
  }
}

class TextEncoder {
  get encoding() {
    return "utf-8";
  }
  encode(text = "") {
    return new Uint8Array(native.encode(String(text)));
  }
  encodeInto(text, target) {
    let read = 0;
    let written = 0;
    for (const character of String(text)) {
      const bytes = this.encode(character);
      if (written + bytes.length > target.length) break;
      target.set(bytes, written);
      written += bytes.length;
      read += character.length;
    }
    return { read, written };
  }
}
class TextDecoder {
  #charset;
  #options;
  constructor(label = "utf-8", options = {}) {
    this.#charset = native.charset(String(label));
    if (!this.#charset) throw new RangeError(`The "${label}" encoding is not supported`);
    this.#options = { fatal: Boolean(options.fatal), ignoreBOM: Boolean(options.ignoreBOM) };
  }
  get encoding() {
    return this.#charset;
  }
  get fatal() {
    return this.#options.fatal;
  }
  get ignoreBOM() {
    return this.#options.ignoreBOM;
  }
  decode(data = new Uint8Array(0), options = {}) {
    if (options.stream) throw new TypeError("TextDecoder.decode: `stream` is not supported by Portopus");
    return native.decode(host.bytes(data), this.#charset, this.fatal, this.ignoreBOM);
  }
}

function invalidCharacter() {
  return new DOMException("The string to be decoded or encoded contains invalid characters.", "InvalidCharacterError");
}
function btoa(text) {
  const bytes = String(text);
  if (/[^\0-\xff]/.test(bytes)) throw invalidCharacter();
  return Buffer.from(bytes, "latin1").toString("base64");
}
function atob(text) {
  const base64 = String(text).replace(/[\t\n\f\r ]/g, "").replace(/^((?:.{4})*(?:.{2}==|.{3}=))$/, (s) => s.replace(/=+$/, ""));
  if (/[^A-Za-z0-9+/]/.test(base64) || base64.length % 4 === 1) throw invalidCharacter();
  return Buffer.from(base64, "base64").toString("latin1");
}

function structuredClone(value, { transfer } = {}) {
  if (transfer?.length) throw new DOMException("Transferring is not supported by Portopus", "DataCloneError");
  const seen = new Map();
  const fail = (v) => new DOMException(`${typeof v === "symbol" ? String(v) : typeof v} could not be cloned.`, "DataCloneError");
  const copy = (v) => {
    if (typeof v === "function" || typeof v === "symbol") throw fail(v);
    if (v === null || typeof v !== "object") return v;
    if (seen.has(v)) return seen.get(v);
    const keep = (made) => {
      seen.set(v, made);
      return made;
    };
    if (v instanceof Date) return keep(new Date(v.getTime()));
    if (v instanceof RegExp) return keep(new RegExp(v.source, v.flags));
    if (v instanceof ArrayBuffer) return keep(v.slice(0));
    if (v instanceof DataView) return keep(new DataView(copy(v.buffer), v.byteOffset, v.byteLength));
    if (ArrayBuffer.isView(v)) {
      const Type = Buffer.isBuffer(v) ? Uint8Array : v.constructor;
      return keep(new Type(copy(v.buffer), v.byteOffset, v.length));
    }
    if (v instanceof String || v instanceof Number || v instanceof Boolean) return keep(Object(v.valueOf()));
    if (v instanceof Map) {
      const made = keep(new Map());
      for (const [k, x] of v) made.set(copy(k), copy(x));
      return made;
    }
    if (v instanceof Set) {
      const made = keep(new Set());
      for (const x of v) made.add(copy(x));
      return made;
    }
    if (v instanceof Error) {
      const made = keep(new ({ EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError }[v.name] ?? Error)(v.message));
      if ("cause" in v) made.cause = copy(v.cause);
      return made;
    }
    if (v instanceof Promise || v instanceof WeakMap || v instanceof WeakSet || v instanceof WeakRef) throw fail(v);
    const made = keep(Array.isArray(v) ? new Array(v.length) : {});
    for (const key of Object.keys(v)) made[key] = copy(v[key]);
    return made;
  };
  return copy(value);
}

class Event {
  constructor(type, options = {}) {
    this.type = String(type);
    this.cancelable = Boolean(options.cancelable);
    this.defaultPrevented = false;
    this.target = null;
  }
  preventDefault() {
    if (this.cancelable) this.defaultPrevented = true;
  }
}
class EventTarget {
  #listeners = [];
  addEventListener(type, f, options) {
    if (!f || this.#listeners.some((l) => l.type === type && l.f === f)) return;
    this.#listeners.push({ type, f, once: Boolean(options?.once) });
  }
  removeEventListener(type, f) {
    this.#listeners = this.#listeners.filter((l) => l.type !== type || l.f !== f);
  }
  dispatchEvent(event) {
    event.target = this;
    for (const listener of this.#listeners.filter((l) => l.type === event.type)) {
      if (listener.once) this.removeEventListener(listener.type, listener.f);
      try {
        if (typeof listener.f === "function") listener.f.call(this, event);
        else listener.f.handleEvent(event);
      } catch (e) {
        host.report(e);
      }
    }
    return !event.defaultPrevented;
  }
}

const abortReason = () => new DOMException("This operation was aborted", "AbortError");
let abort;
class AbortSignal extends EventTarget {
  #reason;
  onabort = null;
  static {
    abort = (signal, reason = abortReason()) => {
      if (signal.aborted) return;
      signal.#reason = reason;
      const event = new Event("abort");
      if (typeof signal.onabort === "function") signal.addEventListener("abort", signal.onabort, { once: true });
      signal.dispatchEvent(event);
    };
  }
  get aborted() {
    return this.#reason !== undefined;
  }
  get reason() {
    return this.#reason;
  }
  throwIfAborted() {
    if (this.aborted) throw this.#reason;
  }
  static abort(reason) {
    const signal = new AbortSignal();
    abort(signal, reason);
    return signal;
  }
  static timeout(ms) {
    const signal = new AbortSignal();
    setTimeout(() => abort(signal, new DOMException("The operation timed out", "TimeoutError")), ms);
    return signal;
  }
  static any(signals) {
    const signal = new AbortSignal();
    for (const source of signals) {
      if (source.aborted) abort(signal, source.reason);
      else source.addEventListener("abort", () => abort(signal, source.reason), { once: true });
    }
    return signal;
  }
}
class AbortController {
  #signal = new AbortSignal();
  get signal() {
    return this.#signal;
  }
  abort(reason) {
    abort(this.#signal, reason);
  }
}

class Blob {
  #bytes;
  #type;
  constructor(parts = [], options = {}) {
    this.#bytes = Buffer.concat(
      Array.from(parts, (part) => {
        if (part instanceof Blob) return part.#bytes;
        if (part instanceof ArrayBuffer) return Buffer.from(part);
        if (ArrayBuffer.isView(part)) return Buffer.from(part.buffer, part.byteOffset, part.byteLength);
        return Buffer.from(String(part));
      }),
    );
    this.#type = String(options.type ?? "").toLowerCase();
  }
  get size() {
    return this.#bytes.length;
  }
  get type() {
    return this.#type;
  }
  async arrayBuffer() {
    return new Uint8Array(this.#bytes).buffer;
  }
  async bytes() {
    return new Uint8Array(this.#bytes);
  }
  async text() {
    return this.#bytes.toString("utf8");
  }
  slice(start, end, type) {
    return new Blob([this.#bytes.subarray(start, end)], { type });
  }
}

/** The engine ignores the locale. Grouping by thousands in English covers most uses in tests. */
function toLocaleString(locale, options = {}) {
  const value = Number(this);
  if (!Number.isFinite(value) || (options.style && options.style !== "decimal")) return String(value);
  const least = options.minimumFractionDigits ?? 0;
  const most = options.maximumFractionDigits ?? Math.max(3, least);
  let [whole, fraction = ""] = Math.abs(value).toFixed(most).split(".");
  while (fraction.length > least && fraction.endsWith("0")) fraction = fraction.slice(0, -1);
  if (options.useGrouping !== false) whole = whole.replace(/\B(?=(\d{3})+$)/g, ",");
  return `${value < 0 && (Number(whole.replace(/,/g, "")) || Number(fraction)) ? "-" : ""}${whole}${fraction && `.${fraction}`}`;
}

exports.install = (define) => {
  const classes = { URL, URLSearchParams, TextEncoder, TextDecoder, Event, EventTarget, AbortSignal, AbortController, Blob };
  for (const [name, value] of Object.entries({ ...classes, atob, btoa, structuredClone })) define(name, value);
  Object.defineProperty(Number.prototype, "toLocaleString", { value: toLocaleString, writable: true, configurable: true });
};
