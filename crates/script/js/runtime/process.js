// The little of Node's `process` that the libraries look at. Scripts do not see it.
module.exports = {
  argv: [],
  browser: true,
  env: {},
  platform: "browser",
  version: "",
  versions: {},
  cwd: () => "/",
  emitWarning() {},
  nextTick: (f, ...args) => queueMicrotask(() => f(...args)),
};
