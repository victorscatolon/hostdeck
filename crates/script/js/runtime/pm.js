const host = require("hostdeck:host");
const { config } = host;

/** Asking for something that does not exist here has to fail: `undefined` would make a test pass or fail by accident. */
function strict(path, target) {
  return new Proxy(target, {
    get(object, key) {
      if (typeof key === "symbol" || key in object || key === "then" || key === "toJSON") return object[key];
      throw new TypeError(`${path}.${key} is not supported by Hostdeck`);
    },
  });
}
/** Read-only members, each one built when it is read for the first time. */
function members(object, list) {
  for (const [name, get] of Object.entries(list)) {
    let value;
    let ready = false;
    Object.defineProperty(object, name, {
      enumerable: true,
      get() {
        if (!ready) {
          value = get();
          ready = true;
        }
        return value;
      },
      // Assigning does nothing, as in Postman.
      set() {},
    });
  }
  return object;
}
const unsupported = (name, why) => {
  throw new Error(`pm.${name} is not supported by Hostdeck${why ? `: ${why}` : ""}`);
};

let current;
const http = () => require("http");
const request = () => (current ??= http().current(config.request));

function sendRequest(target, callback) {
  const promise = (async () => http().response(await host.call({ send: http().outgoing(target) })))();
  if (typeof callback !== "function") return promise;
  promise
    .then(
      (response) => callback.call(api, null, response, { cookies: response.cookies }),
      (error) => callback.call(api, error),
    )
    .catch(host.report);
  return api;
}

const preRequest = config.stage === "preRequest";
const { info } = config;

const execution = () => {
  const location = [...info.location];
  Object.defineProperty(location, "current", { value: config.origin === "collection" ? info.location[0] : config.origin });
  return strict("pm.execution", {
    location,
    setNextRequest(name) {
      if (name === undefined) return;
      host.say({ next: name === null ? null : String(name) });
    },
    skipRequest() {
      if (!preRequest) throw new TypeError("pm.execution.skipRequest only works in a pre-request script");
      host.say("skip");
      // The engine ends the script here.
      for (;;);
    },
    async runRequest(id, options) {
      if (!id) throw new Error("runRequest: collection request id not provided");
      const variables = { ...options?.variables };
      return http().response(await host.call({ runRequest: { id: String(id), variables } }));
    },
  });
};

const visualizer = () =>
  strict("pm.visualizer", {
    set(template, data, options) {
      if (typeof template !== "string") throw new Error(`Invalid template. Template must be of type string, found ${typeof template}`);
      if (data && typeof data !== "object") throw new Error(`Invalid data. Data must be an object, found ${typeof data}`);
      if (options && typeof options !== "object") throw new Error(`Invalid options. Options must be an object, found ${typeof options}`);
      host.say({ visualizer: require("handlebars").compile(template, options ?? {})(data ?? {}) });
    },
    clear: () => host.say({ visualizer: null }),
  });

const vault = () => {
  const readOnly = async (name) => unsupported(`vault.${name}`, "saved keys are only changed in the app");
  return strict("pm.vault", {
    async get(name) {
      const answer = await host.call({ vault: { name: String(name) } });
      return answer ? answer[0] : undefined;
    },
    set: () => readOnly("set"),
    unset: () => readOnly("unset"),
  });
};

const api = strict(
  "pm",
  members(
    {},
    {
      info: () =>
        Object.freeze({
          eventName: info.eventName || (preRequest ? "prerequest" : "test"),
          iteration: info.iteration,
          iterationCount: info.iterationCount,
          requestName: info.requestName,
          requestId: info.requestId,
        }),
      test: () => require("tests").test,
      expect: () => require("expect").expect,
      request: () => request().request,
      response: () => (config.response ? http().response(config.response) : undefined),
      environment: () => require("variables").environment,
      collectionVariables: () => require("variables").collection,
      globals: () => require("variables").globals,
      variables: () => require("variables").variables,
      iterationData: () => require("variables").data,
      cookies: () => require("cookies").list(),
      sendRequest: () => sendRequest,
      execution,
      visualizer,
      vault,
      require: () => () => unsupported("require", "it would run code downloaded at that moment"),
      mock: () => unsupported("mock"),
      datasets: () => unsupported("datasets"),
      state: () => unsupported("state"),
      message: () => unsupported("message", "only requests over HTTP run scripts"),
    },
  ),
);

exports.api = api;
exports.strict = strict;
/** The request with the changes of the script. */
exports.request = () => (current ? current.result() : config.request);
