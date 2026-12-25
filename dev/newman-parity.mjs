/**
 * Runs the scripts in `crates/script/tests/parity/scripts/` with Newman, against a small local server, and writes what
 * happened to `crates/script/tests/parity/expected.json`. The Rust test `parity` compares our engine with that file, so
 * Newman is only needed to change the scripts. It is not a dependency of the project:
 *
 *     npm install --prefix <scratch folder> newman
 *     node dev/newman-parity.mjs <scratch folder> [--check]
 *
 * With `--check`, it writes nothing and fails if the results changed.
 */
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const DIR = fileURLToPath(new URL("../crates/script/tests/parity/", import.meta.url));
const PORT = 48123;
/** Each one has a server of its own, on the following ports. */
const WORKERS = 6;
const address = (port) => `http://127.0.0.1:${port}`;
const folder = process.argv[2];
if (!folder) {
  console.error("Usage: node dev/newman-parity.mjs <folder where Newman is installed> [--check]");
  process.exit(2);
}
const newman = createRequire(join(resolve(folder), "package.json"))("newman");

const USER = {
  id: "u1",
  name: "Ana",
  age: 23,
  email: null,
  type: "Customer",
  tags: ["a", "b"],
  address: { city: "Lisbon" },
  items: [
    { id: 1, price: 5 },
    { id: 2, price: 50 },
  ],
  result: { created: true, errors: [], extra: 1 },
};

/** Notes what it receives in the list that `take` gives, and starts another. */
function listen(port) {
  let exchanges = [];
  const server = createServer((req, res) => {
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => {
      const seen = { method: req.method, path: req.url, foo: req.headers["x-foo"], body: Buffer.concat(chunks).toString() };
      const status = req.url.startsWith("/echo") ? 201 : Number(/^\/status\/(\d+)/.exec(req.url)?.[1] ?? 200);
      const body = JSON.stringify(req.url.startsWith("/echo") ? { ...USER, request: seen } : seen);
      const headers = { "Content-Type": "application/json; charset=utf-8", "X-Request-Id": "r-1", "Content-Length": String(Buffer.byteLength(body)) };
      if (req.url.startsWith("/echo")) headers["Set-Cookie"] = "session=xyz; Path=/";
      if (!req.url.startsWith("/other")) exchanges.push({ method: req.method, path: req.url, status, reason: res.statusMessage ?? "", headers, body });
      res.sendDate = false;
      res.writeHead(status, headers).end(body);
    });
  });
  const take = () => {
    const list = exchanges;
    exchanges = [];
    return list;
  };
  return new Promise((ready, fail) => server.once("error", fail).listen(port, "127.0.0.1", () => ready({ server, take, base: address(port) })));
}

const values = (o) => Object.entries(o).map(([key, value]) => ({ key, value }));
const INITIAL = {
  environment: { base: address(PORT), stage: "test", old: "1", shared: "from environment" },
  collection: { shared: "from collection", api: "v1" },
  globals: { shared: "from globals" },
};
const plain = (list) => Object.fromEntries(list.map(({ key, value }) => [key, value ?? null]));

function run(source, { take, base }) {
  const parts = source.split(/^\/\/ ---- (pre-request|test) ----\n/m);
  const [pre, test] = parts.length > 1 ? [parts[2], parts[4]] : ["", parts[0]];
  const script = (listen, text) => ({ listen, script: { type: "text/javascript", exec: text.split("\n") } });
  const collection = {
    info: { name: "parity", schema: "https://schema.getpostman.com/json/collection/v2.1.0/collection.json" },
    variable: values(INITIAL.collection),
    item: [
      {
        name: "main",
        event: [script("prerequest", pre), script("test", test)],
        request: {
          method: "POST",
          url: `${base}/echo?x=1`,
          header: [{ key: "Content-Type", value: "application/json" }],
          body: { mode: "raw", raw: '{"hello":"world"}' },
        },
      },
      ...["second", "third"].map((name) => ({ name, request: `${base}/other` })),
    ],
  };
  take();
  return new Promise((done, fail) => {
    const out = { tests: [], logs: [], errors: [], ran: [] };
    // The summary has the collection as it was loaded, without what the scripts set.
    let variables = INITIAL.collection;
    newman
      .run({
        collection,
        environment: { name: "Local", values: values({ ...INITIAL.environment, base }) },
        globals: { values: values(INITIAL.globals) },
        reporters: [],
      })
      .on("assertion", (_, { assertion, skipped, error }) => {
        const message = error && (error.name === "AssertionError" ? error.message : `${error.name}: ${error.message}`);
        out.tests.push({ name: assertion, status: skipped ? "skipped" : error ? "failed" : "passed", ...(error && { message }) });
      })
      .on("console", (_, { level, messages }) => out.logs.push([level, messages.join(" ")]))
      .on("script", (error, { execution }) => {
        if (error) out.errors.push(error.message ? `${error.name}: ${error.message}` : String(error));
        if (execution?.collectionVariables) variables = plain(execution.collectionVariables.values.all());
      })
      .on("request", (_, { item }) => item.name && out.ran.push(item.name))
      .on("done", (error, summary) => {
        if (error) return fail(error);
        const environment = plain(summary.environment.values.all());
        const exchanges = take();
        const main = exchanges.find((e) => e.path.startsWith("/echo"));
        const sent = exchanges.filter((e) => e !== main);
        return done({ ...out, environment, collection: variables, globals: plain(summary.globals.values.all()), main, sent });
      });
  });
}

const names = readdirSync(join(DIR, "scripts")).sort();
const results = Object.fromEntries(names.map((file) => [file.replace(/\.js$/, ""), null]));
await Promise.all(
  Array.from({ length: WORKERS }, async (_, i) => {
    const worker = await listen(PORT + i);
    for (let file = names.shift(); file; file = names.shift()) {
      const result = await run(readFileSync(join(DIR, "scripts", file), "utf8"), worker);
      results[file.replace(/\.js$/, "")] = JSON.parse(JSON.stringify(result).replaceAll(worker.base, address(PORT)));
    }
    worker.server.close();
    worker.server.closeAllConnections();
  }),
);

const text = `${JSON.stringify({ initial: INITIAL, results }, null, 1)}\n`;
const target = join(DIR, "expected.json");
if (!process.argv.includes("--check")) {
  writeFileSync(target, text);
  console.log(`${Object.keys(results).length} scripts`);
} else if (readFileSync(target, "utf8") !== text) {
  console.error("The results of Newman are not those in expected.json");
  process.exit(1);
}
