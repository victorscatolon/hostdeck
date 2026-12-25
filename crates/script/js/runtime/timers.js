const native = require("hostdeck:native");
const host = require("hostdeck:host");

const active = new Map();
let last = 0;

function add(f, ms, args, every) {
  if (typeof f !== "function") throw new TypeError("The callback of a timer must be a function");
  if (active.size >= native.maxTimers()) native.abort(`the script has more timers than allowed (${native.maxTimers()})`);
  const delay = Math.max(every ? 1 : 0, Number(ms) || 0);
  const id = ++last;
  active.set(id, { f, args, due: native.now() + delay, every: every ? delay : undefined });
  return id;
}
const clear = (id) => {
  active.delete(Number(id));
};
function first() {
  let found;
  for (const entry of active) if (!found || entry[1].due < found[1].due) found = entry;
  return found;
}

exports.api = {
  setTimeout: (f, ms, ...args) => add(f, Math.max(1, Number(ms) || 0), args),
  setInterval: (f, ms, ...args) => add(f, ms, args, true),
  setImmediate: (f, ...args) => add(f, 0, args),
  clearTimeout: clear,
  clearInterval: clear,
  clearImmediate: clear,
};

/** Milliseconds until the next one. */
exports.next = () => {
  const timer = first();
  return timer && Math.max(0, timer[1].due - native.now());
};
exports.fire = () => {
  const [id, timer] = first();
  if (timer.every === undefined) active.delete(id);
  else timer.due = native.now() + timer.every;
  try {
    timer.f(...timer.args);
  } catch (e) {
    host.report(e);
  }
};
