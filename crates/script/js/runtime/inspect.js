// Values as text, for the console and the messages of errors, close to what Node writes.
const DEPTH = 8;
const ITEMS = 200;
const WIDTH = 100;
const STRING = 10000;
const tag = (v) => Object.prototype.toString.call(v).slice(8, -1);

function name(value) {
  const constructor = Object.getPrototypeOf(value)?.constructor;
  return typeof constructor === "function" ? constructor.name : "";
}
const quote = (s) => {
  const text = s.length > STRING ? `${s.slice(0, STRING)}... ${s.length - STRING} more characters` : s;
  return `'${text.replace(/[\\']/g, "\\$&").replace(/\n/g, "\\n").replace(/\r/g, "\\r").replace(/\t/g, "\\t")}'`;
};
const isError = (v) => v instanceof Error || (typeof v === "object" && v !== null && tag(v) === "Error");

function primitive(v) {
  switch (typeof v) {
    case "string":
      return quote(v);
    case "bigint":
      return `${v}n`;
    case "function":
      return `[${/^class\b/.test(Function.prototype.toString.call(v)) ? "class" : "Function"}${v.name ? `: ${v.name}` : " (anonymous)"}]`;
    case "number":
      return Object.is(v, -0) ? "-0" : String(v);
    default:
      return String(v);
  }
}

function list(prefix, open, items, close, indent) {
  if (!items.length) return `${prefix}${open}${close}`;
  const space = open === "[" ? "" : " ";
  const line = `${prefix}${open}${space || " "}${items.join(", ")} ${close}`;
  if (line.length + indent.length <= WIDTH && !line.includes("\n")) return line;
  return `${prefix}${open}\n${items.map((i) => `${indent}  ${i}`).join(",\n")}\n${indent}${close}`;
}

function inspect(value, seen = [], indent = "") {
  if (value === null || typeof value !== "object") return primitive(value);
  if (seen.includes(value)) return "[Circular]";
  const type = name(value);
  if (isError(value)) return seen.length ? `[${title(value)}]` : withStack(value);
  if (value instanceof Date) return Number.isNaN(value.getTime()) ? "Invalid Date" : value.toISOString();
  if (value instanceof RegExp) return String(value);
  if (value instanceof Promise) return "Promise {}";
  if (value instanceof WeakMap || value instanceof WeakSet) return `${type} {}`;
  if (value instanceof ArrayBuffer) return `ArrayBuffer { byteLength: ${value.byteLength} }`;
  if (value instanceof String || value instanceof Number || value instanceof Boolean) return `[${type}: ${primitive(value.valueOf())}]`;
  if (value instanceof Uint8Array && typeof value.readUInt8 === "function") {
    const hex = Array.from(value.subarray(0, 50), (b) => b.toString(16).padStart(2, "0"));
    return `<Buffer ${[...hex, ...(value.length > 50 ? [`... ${value.length - 50} more bytes`] : [])].join(" ")}>`;
  }
  if (seen.length >= DEPTH) return Array.isArray(value) ? "[Array]" : `[${type || "Object"}]`;

  const inside = [...seen, value];
  const next = `${indent}  `;
  const show = (v) => inspect(v, inside, next);
  const more = (n) => (n > ITEMS ? [`... ${n - ITEMS} more`] : []);
  if (Array.isArray(value) || ArrayBuffer.isView(value)) {
    const items = Array.from({ length: Math.min(value.length ?? 0, ITEMS) }, (_, i) => show(value[i]));
    const prefix = Array.isArray(value) ? "" : `${type}(${value.length ?? value.byteLength}) `;
    return list(prefix, "[", [...items, ...more(value.length ?? 0)], "]", indent);
  }
  if (value instanceof Map) {
    const items = [...value].slice(0, ITEMS).map(([k, v]) => `${show(k)} => ${show(v)}`);
    return list(`Map(${value.size}) `, "{", [...items, ...more(value.size)], "}", indent);
  }
  if (value instanceof Set) return list(`Set(${value.size}) `, "{", [...[...value].slice(0, ITEMS).map(show), ...more(value.size)], "}", indent);
  // Objects of the SDK have parents and prototypes that only make noise.
  if (type.startsWith("Postman") && typeof value.toJSON === "function") return inspect(value.toJSON(), inside, indent);
  const keys = Object.keys(value);
  const items = keys.slice(0, ITEMS).map((k) => {
    let text;
    try {
      text = show(value[k]);
    } catch (e) {
      text = `[Getter: ${title(e)}]`;
    }
    return `${/^[A-Za-z_$][\w$]*$/.test(k) ? k : quote(k)}: ${text}`;
  });
  return list(type && type !== "Object" ? `${type} ` : "", "{", [...items, ...more(keys.length)], "}", indent);
}

/** `Name: message` */
function title(e) {
  try {
    const kind = e.name === undefined ? "Error" : String(e.name);
    const message = String(e.message ?? "");
    return kind && message ? `${kind}: ${message}` : message || kind;
  } catch {
    return "Error";
  }
}
function withStack(e) {
  const stack = typeof e.stack === "string" ? e.stack.split("\n").filter((l) => /\bscript:\d/.test(l)) : [];
  return [title(e), ...stack.map((l) => `    ${l.trim()}`)].join("\n");
}

exports.inspect = (value) => inspect(value);
exports.title = title;
/** Message and stack of anything that was thrown. */
exports.describe = (reason) => {
  if (isError(reason)) return { message: title(reason), stack: typeof reason.stack === "string" ? reason.stack : "" };
  try {
    return { message: typeof reason === "string" ? reason : inspect(reason), stack: "" };
  } catch {
    return { message: "the script threw a value that cannot be shown", stack: "" };
  }
};
