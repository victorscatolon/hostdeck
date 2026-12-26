const host = require("portopus:host");
const { inspect } = require("inspect");

/** Of one line; the native side limits the total. */
const MAX = 200000;

const write = (level, args) => {
  const text = args.map((a) => (typeof a === "string" ? a : inspect(a))).join(" ");
  const cut = text.length > MAX ? `${text.slice(0, MAX)}\n... ${text.length - MAX} more characters` : text;
  host.say({ log: { level, text: cut, at: host.now() } });
};
for (const level of ["debug", "log", "info", "warn", "error"]) exports[level] = (...args) => write(level, args);
exports.dir = (value) => write("log", [value]);
exports.table = (value) => write("log", [value]);
exports.trace = (...args) => write("debug", args);
exports.assert = (ok, ...args) => {
  if (!ok) write("error", ["Assertion failed", ...args]);
};
// The lines already sent stay: they may explain an error.
exports.clear = () => {};
