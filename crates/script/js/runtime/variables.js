// The scopes are those of the SDK, as in Postman; here they gain secrets that are only asked for when read, and tell
// the app what changed.
const host = require("hostdeck:host");
const { VariableScope } = require("postman-collection");

/** Text for the app, and how to get the value back in the next script. */
function encode(value) {
  if (typeof value === "string") return [value, "text"];
  if (value === undefined || value === null) return ["", "null"];
  if (typeof value !== "function") {
    try {
      const json = JSON.stringify(value);
      if (json !== undefined && json !== "null") return [json, "json"];
    } catch {
      // With a cycle, or a bigint.
    }
  }
  return [String(value), "text"];
}
const decode = (text, kind) => (kind === "json" ? JSON.parse(text) : kind === "null" ? null : text);

/** The SDK calls a value that is a function when something reads it. */
function secret(scope, key) {
  let asked = false;
  let value;
  return () => {
    if (!asked) {
      const answer = host.ask({ secret: { scope, key } });
      value = answer ? decode(answer[0], answer[1]) : undefined;
      asked = true;
    }
    return value;
  };
}

function hidden(object, members) {
  for (const [name, value] of Object.entries(members)) {
    Object.defineProperty(object, name, { value, writable: true, configurable: true });
  }
}

function scope(id, name) {
  const list = host.config.variables.find(([s]) => s === id)?.[1] ?? [];
  const values = list.map(({ key, value, kind }) => ({ key, value: value === null ? secret(id, key) : decode(value, kind) }));
  const made = new VariableScope({ name, values });
  const change = (key, value, kind) => host.say({ change: { scope: id, key: String(key), value, kind } });
  const { set, unset, clear } = VariableScope.prototype;
  hidden(made, {
    set(key, value, options) {
      if (key === undefined || key === null || key === "") throw new TypeError("A variable needs a name");
      set.call(this, key, value, options);
      change(key, ...encode(value));
    },
    unset(key) {
      const existed = this.values.has(key);
      unset.call(this, key);
      if (existed) change(key, null, "null");
    },
    clear() {
      const keys = new Set(this.values.map((v) => v.key));
      clear.call(this);
      for (const key of keys) change(key, null, "null");
    },
  });
  return made;
}

exports.environment = scope("environment", host.config.info.environmentName);
exports.collection = scope("collection");
exports.globals = scope("global");
exports.data = new VariableScope();
exports.data.syncVariablesFrom(host.config.data);

const local = scope("local");
for (const layer of [exports.data, exports.environment, exports.collection, exports.globals]) local.addLayer(layer.values);
exports.variables = local;

exports.replace = (text) => (text.includes("{{") ? local.replaceIn(text) : text);
