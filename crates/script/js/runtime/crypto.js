// Web Crypto on the native side: hashes, HMAC, AES-CBC and AES-GCM, PBKDF2, and RSA and ECDSA signatures.
const native = require("portopus:native");
const host = require("portopus:host");

const error = (name, message) => new DOMException(message, name);
const unsupported = (what) => error("NotSupportedError", `${what} is not supported by Portopus`);
const bytes = (data, what = "data") => {
  if (!(data instanceof ArrayBuffer) && !ArrayBuffer.isView(data)) throw new TypeError(`The ${what} must be an ArrayBuffer or a view of one`);
  return host.bytes(data);
};
const buffer = (text) => Uint8Array.from(text, (c) => c.charCodeAt(0)).buffer;
const base64url = (text) => btoa(text).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const fromBase64url = (text) => atob(String(text).replace(/-/g, "+").replace(/_/g, "/"));

const HASHES = { "SHA-1": 20, "SHA-256": 32, "SHA-384": 48, "SHA-512": 64 };
const ALGORITHMS = ["HMAC", "AES-CBC", "AES-GCM", "PBKDF2", "RSASSA-PKCS1-v1_5", "RSA-PSS", "ECDSA"];
const CURVES = ["P-256", "P-384", "P-521"];
const block = (hash) => (HASHES[hash] > 32 ? 128 : 64);
const known = (list, name, what) => {
  const found = list.find((n) => n.toLowerCase() === String(name).toLowerCase());
  if (!found) throw unsupported(`${what} ${String(name)}`);
  return found;
};
const hashOf = (hash) => known(Object.keys(HASHES), hash?.name ?? hash, "the hash");
const algorithmOf = (algorithm) => known(ALGORITHMS, algorithm?.name ?? algorithm, "the algorithm");
const isRsa = (name) => name.startsWith("RSA");

let make;
let data;
class CryptoKey {
  #data;
  #fields;
  static {
    make = (raw, fields) => {
      const key = new CryptoKey(make);
      key.#data = raw;
      key.#fields = fields;
      return key;
    };
    data = (key) => key.#data;
  }
  constructor(token) {
    if (token !== make) throw new TypeError("Illegal constructor");
  }
  get type() {
    return this.#fields.type;
  }
  get extractable() {
    return this.#fields.extractable;
  }
  get algorithm() {
    return this.#fields.algorithm;
  }
  get usages() {
    return [...this.#fields.usages];
  }
}

/** The bytes of a key, if it can be used like this. */
function use(key, algorithm, usage) {
  if (!(key instanceof CryptoKey)) throw new TypeError("The key must be a CryptoKey");
  const name = algorithmOf(algorithm);
  if (key.algorithm.name !== name) throw error("InvalidAccessError", `The key is for ${key.algorithm.name}, not ${name}`);
  if (!key.usages.includes(usage)) throw error("InvalidAccessError", `The key does not allow "${usage}"`);
  return name;
}
const run = (f) => {
  try {
    return f();
  } catch (e) {
    throw e instanceof DOMException || e instanceof TypeError ? e : error("OperationError", e.message);
  }
};

function importKey(format, source, algorithm, extractable, usages) {
  const name = algorithmOf(algorithm);
  const list = Array.from(usages, String);
  const jwk = format === "jwk";
  if (jwk && (source === null || typeof source !== "object")) throw new TypeError("The JWK must be an object");
  if (isRsa(name) || name === "ECDSA") {
    const kind = isRsa(name) ? "RSA" : known(CURVES, algorithm.namedCurve, "the curve");
    const input = jwk ? host.bytes(native.encode(JSON.stringify(source))) : bytes(source, "key");
    const raw = run(() => host.bytes(native.importKey(kind, String(format), input)));
    const type = format === "pkcs8" || (jwk && source.d !== undefined) ? "private" : "public";
    const described = isRsa(name) ? { name, hash: { name: hashOf(algorithm.hash) } } : { name, namedCurve: kind };
    return make(raw, { type, extractable: type === "public" || Boolean(extractable), algorithm: described, usages: list });
  }
  if (format !== "raw" && !jwk) throw unsupported(`the key format ${format} for ${name}`);
  const raw = jwk ? fromBase64url(source.k) : bytes(source, "key");
  if (name === "PBKDF2" && extractable) throw new SyntaxError("A PBKDF2 key cannot be extractable");
  let described = { name };
  if (name === "HMAC") described = { name, hash: { name: hashOf(algorithm.hash) }, length: raw.length * 8 };
  if (name.startsWith("AES")) {
    if (![16, 24, 32].includes(raw.length)) throw error("DataError", "An AES key has 128, 192 or 256 bits");
    described = { name, length: raw.length * 8 };
  }
  return make(raw, { type: "secret", extractable: Boolean(extractable), algorithm: described, usages: list });
}

function cipher(encrypt, algorithm, key, source) {
  const name = use(key, algorithm, encrypt ? "encrypt" : "decrypt");
  const iv = bytes(algorithm.iv, "iv");
  const input = bytes(source);
  if (name === "AES-CBC") return run(() => native.aesCbc(encrypt, data(key), iv, input));
  if (name !== "AES-GCM") throw unsupported(`encrypting with ${name}`);
  if ((algorithm.tagLength ?? 128) !== 128) throw unsupported("an AES-GCM tag that does not have 128 bits");
  const extra = algorithm.additionalData ? bytes(algorithm.additionalData, "additionalData") : "";
  return run(() => native.aesGcm(encrypt, data(key), iv, extra, input));
}

function length({ name, length: bits, hash }) {
  if (name === "HMAC") return bits ?? block(hashOf(hash)) * 8;
  if (![128, 192, 256].includes(bits)) throw error("OperationError", "An AES key has 128, 192 or 256 bits");
  return bits;
}

/** Every member is asynchronous, so that an error is a rejection. */
const subtle = {
  async digest(algorithm, source) {
    const name = hashOf(algorithm);
    return native.digest(name, bytes(source));
  },
  async importKey(format, source, algorithm, extractable, usages) {
    return importKey(format, source, algorithm, extractable, usages);
  },
  async exportKey(format, key) {
    if (!(key instanceof CryptoKey)) throw new TypeError("The key must be a CryptoKey");
    if (!key.extractable) throw error("InvalidAccessError", "The key is not extractable");
    const secret = key.type === "secret";
    if (format === "raw" && secret) return buffer(data(key));
    if (format === "jwk" && secret) return { kty: "oct", k: base64url(data(key)), ext: true, key_ops: key.usages };
    if ((format === "pkcs8" && key.type === "private") || (format === "spki" && key.type === "public")) return buffer(data(key));
    throw unsupported(`exporting this key as ${format}`);
  },
  async generateKey(algorithm, extractable, usages) {
    const name = algorithmOf(algorithm);
    if (name !== "HMAC" && !name.startsWith("AES")) throw unsupported(`generating keys for ${name}`);
    return importKey("raw", native.random(length({ ...algorithm, name }) / 8), algorithm, extractable, usages);
  },
  async sign(algorithm, key, source) {
    const name = use(key, algorithm, "sign");
    const input = bytes(source);
    const raw = data(key);
    if (name === "HMAC") return native.hmac(key.algorithm.hash.name, raw, input);
    if (key.type !== "private") throw error("InvalidAccessError", "Signing needs a private key");
    if (name === "ECDSA") return run(() => native.ecSign(key.algorithm.namedCurve, hashOf(algorithm.hash), raw, input));
    const salt = name === "RSA-PSS" ? Number(algorithm.saltLength) : null;
    return run(() => native.rsaSign(key.algorithm.hash.name, raw, salt, input));
  },
  async verify(algorithm, key, signature, source) {
    const name = use(key, algorithm, "verify");
    const [given, input, raw] = [bytes(signature, "signature"), bytes(source), data(key)];
    if (name === "HMAC") {
      const expected = host.bytes(native.hmac(key.algorithm.hash.name, raw, input));
      let different = expected.length ^ given.length;
      for (let i = 0; i < expected.length; i++) different |= expected.charCodeAt(i) ^ given.charCodeAt(i);
      return different === 0;
    }
    if (key.type !== "public") throw error("InvalidAccessError", "Verifying needs a public key");
    if (name === "ECDSA") return run(() => native.ecVerify(key.algorithm.namedCurve, hashOf(algorithm.hash), raw, input, given));
    const salt = name === "RSA-PSS" ? Number(algorithm.saltLength) : null;
    return run(() => native.rsaVerify(key.algorithm.hash.name, raw, salt, input, given));
  },
  encrypt: async (algorithm, key, source) => cipher(true, algorithm, key, source),
  decrypt: async (algorithm, key, source) => cipher(false, algorithm, key, source),
  async deriveBits(algorithm, key, bits) {
    use(key, algorithm, key.usages?.includes("deriveBits") ? "deriveBits" : "deriveKey");
    if (!bits || bits % 8) throw error("OperationError", "The length must be a multiple of 8");
    return run(() => native.pbkdf2(hashOf(algorithm.hash), data(key), bytes(algorithm.salt, "salt"), algorithm.iterations, bits / 8));
  },
  async deriveKey(algorithm, key, target, extractable, usages) {
    const bits = await subtle.deriveBits(algorithm, key, length({ ...target, name: algorithmOf(target) }));
    return importKey("raw", bits, target, extractable, usages);
  },
};
for (const name of ["wrapKey", "unwrapKey"]) {
  subtle[name] = async () => {
    throw unsupported(`crypto.subtle.${name}`);
  };
}

class SubtleCrypto {}
class Crypto {}
exports.SubtleCrypto = SubtleCrypto;
exports.Crypto = Crypto;
exports.CryptoKey = CryptoKey;
exports.crypto = Object.assign(new Crypto(), {
  subtle: Object.assign(new SubtleCrypto(), subtle),
  randomUUID: () => native.dynamic("$guid"),
  getRandomValues(view) {
    if (!ArrayBuffer.isView(view) || view instanceof Float32Array || view instanceof Float64Array || view instanceof DataView) {
      throw error("TypeMismatchError", "getRandomValues needs an array of integers");
    }
    if (view.byteLength > 65536) throw error("QuotaExceededError", "getRandomValues gives at most 65536 bytes at a time");
    new Uint8Array(view.buffer, view.byteOffset, view.byteLength).set(new Uint8Array(native.random(view.byteLength)));
    return view;
  },
});
