const host = require("hostdeck:host");
const { describe, title } = require("inspect");

const open = new Set();
let count = 0;

function record(name, status, message) {
  host.say({ test: { name, status, message } });
}
/** A failed assertion is its message; anything else also says what it is. */
function reason(e) {
  if (e instanceof Error) return e.name === "AssertionError" ? String(e.message) : title(e);
  return describe(e).message;
}

function test(title, check) {
  const name = String(title);
  count += 1;
  if (typeof check !== "function") {
    record(name, "passed");
    return require("pm").api;
  }
  const entry = { name };
  open.add(entry);
  const end = (failed, e) => {
    if (!open.delete(entry)) return;
    if (failed) record(name, "failed", reason(e));
    else record(name, "passed");
  };
  try {
    if (check.length) {
      check((e) => end(Boolean(e), e));
    } else {
      const result = check();
      if (result instanceof Promise) {
        result.then(
          () => end(false),
          (e) => end(true, e),
        );
      } else {
        end(false);
      }
    }
  } catch (e) {
    end(true, e);
  }
  return require("pm").api;
}
test.skip = (title) => {
  count += 1;
  record(String(title), "skipped");
  return require("pm").api;
};
test.index = () => count;

exports.test = test;
exports.record = record;
/** Nothing else will run: whoever did not finish never will. */
exports.finish = () => {
  for (const { name } of open) record(name, "failed", "the test did not finish: its callback was not called, or its promise did not settle");
  open.clear();
};
