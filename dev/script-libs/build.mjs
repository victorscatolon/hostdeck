/**
 * Bundles the libraries that scripts of the API client can `require`, one compressed file each, into
 * `crates/script/js/libs/`, and writes their licences. Versions are pinned by the lock file:
 *
 *     npm ci --ignore-scripts && npm run build
 */
import { build } from "esbuild";
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliCompressSync, constants } from "node:zlib";

const HERE = fileURLToPath(new URL("./", import.meta.url));
const OUT = fileURLToPath(new URL("../../crates/script/js/", import.meta.url));
const shim = (name) => join(HERE, "shims", `${name}.js`);

/** Name used in `require`, and what is bundled for it. */
const LIBS = {
  ajv: "ajv",
  assert: "assert/build/assert.js",
  buffer: "buffer/index.js",
  chai: "chai",
  "chai-postman": "chai-postman",
  cheerio: "cheerio",
  "crypto-js": "crypto-js",
  // Ours, with the interface of 1.x over the current version.
  "csv-parse/lib/sync": "../shims/csv-parse.cjs",
  events: "events/events.js",
  handlebars: "handlebars/dist/handlebars.js",
  "liquid-json": "liquid-json",
  lodash: "lodash/lodash.js",
  // The global `_` of old scripts, which still has `_.contains` and `_.pluck`.
  // Patched by us, in `vendor/lodash3`.
  lodash3: "lodash3/index.js",
  moment: "moment/moment.js",
  path: "path-browserify",
  "postman-collection": "postman-collection",
  punycode: "punycode/punycode.js",
  querystring: "querystring-es3",
  stream: "stream-browserify",
  string_decoder: "string_decoder/lib/string_decoder.js",
  tv4: "tv4",
  url: "url/url.js",
  util: "util/util.js",
  xml2js: "xml2js",
};
/** Written by us, in `crates/script/js/runtime/`. */
const OWN = ["uuid", "timers", "process"];
const NOT_NEEDED = new Set(["fs", "os"]);

/** Packages without a licence file; the text comes from their readme or repository. */
const LICENCE_TEXT = JSON.parse(readFileSync(join(HERE, "licences.json"), "utf8"));

const names = new Set([...Object.keys(LIBS), ...OWN]);

/** Libraries share the ones that are bundled apart, and what is replaced by native code is left out. */
const share = (self) => ({
  name: "share",
  setup(b) {
    b.onResolve({ filter: /.*/ }, ({ path, importer, kind }) => {
      if (kind === "entry-point") return null;
      if (path === "hostdeck:native") return { path, external: true };
      if (path.endsWith("/dynamic-variables") && importer.includes("postman-collection")) return { path: shim("dynamic-variables") };
      if (path === "css-select" && /[\\/]cheerio[\\/]/.test(importer)) return { path: shim("css-select") };
      if (path === "lodash.pick") return { path: shim("lodash.pick") };
      if (path === "iconv-lite") return { path: shim("iconv-lite") };
      if (NOT_NEEDED.has(path)) return { path, namespace: "empty" };
      const name = path.replace(/^node:/, "").replace(/\/$/, "");
      if (name !== self && names.has(name)) return { path: name, external: true };
      return null;
    });
    b.onLoad({ filter: /.*/, namespace: "empty" }, () => ({ contents: "" }));
  },
});

const packages = new Map();
function collect(inputs) {
  for (const input of inputs) {
    const file = input.split(/[\\/]/);
    // Those copied into `vendor` are reached through a link.
    const at = file.includes("node_modules") ? file.lastIndexOf("node_modules") : file.indexOf("vendor");
    if (at < 0) continue;
    const scoped = file[at + 1].startsWith("@") ? 3 : 2;
    const dir = join(HERE, file.slice(0, at + scoped).join(sep));
    if (packages.has(dir)) continue;
    const { name, version, license, licenses } = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
    const published = name.replace(/^hostdeck-(\D+)\d+$/, "$1");
    const licence = [licenses ?? license ?? "see text"].flat().map((l) => l.type ?? l).join(" OR ");
    const text = readdirSync(dir).filter((f) => /^(licen[cs]e|copying|notice)/i.test(f) && !/\.(js|json)$/i.test(f));
    packages.set(dir, {
      name: published,
      version,
      licence,
      url: `https://www.npmjs.com/package/${published}/v/${version}`,
      text: text.length ? text.map((f) => readFileSync(join(dir, f), "utf8").replaceAll("\r\n", "\n").trim()).join("\n\n") : LICENCE_TEXT[published],
    });
  }
}

rmSync(join(OUT, "libs"), { recursive: true, force: true });
mkdirSync(join(OUT, "libs"), { recursive: true });
let raw = 0;
let compressed = 0;
for (const [name, entry] of Object.entries(LIBS)) {
  const { outputFiles, metafile } = await build({
    absWorkingDir: HERE,
    entryPoints: [join(HERE, "node_modules", entry)].map((p) => (/\.c?js$/.test(p) ? p : entry)),
    bundle: true,
    format: "cjs",
    platform: "browser",
    mainFields: ["main"],
    target: "es2022",
    minify: true,
    // Class names appear in the messages of failed assertions.
    keepNames: name === "chai" || name === "postman-collection",
    legalComments: "none",
    write: false,
    metafile: true,
    logLevel: "warning",
    plugins: [share(name)],
  });
  const code = outputFiles[0].contents;
  collect(Object.keys(metafile.inputs));
  const file = brotliCompressSync(code, {
    params: { [constants.BROTLI_PARAM_QUALITY]: 11, [constants.BROTLI_PARAM_LGWIN]: 22, [constants.BROTLI_PARAM_SIZE_HINT]: code.length },
  });
  writeFileSync(join(OUT, "libs", `${name.replaceAll("/", "-")}.js.br`), file);
  raw += code.length;
  compressed += file.length;
  console.log(`${name.padEnd(20)} ${String(code.length).padStart(8)} ${String(file.length).padStart(8)}`);
}

const list = [...packages.values()].sort((a, b) => a.name.localeCompare(b.name, "en") || a.version.localeCompare(b.version, "en"));
const missing = list.filter((p) => !p.text).map((p) => `${p.name} ${p.version} (${p.licence})`);
if (missing.length) {
  console.error(`No licence text for:\n  ${missing.join("\n  ")}\nAdd it to dev/script-libs/licences.json.`);
  process.exit(1);
}
writeFileSync(join(OUT, "licences.json"), `${JSON.stringify(list, null, 2)}\n`);
console.log(`${"total".padEnd(20)} ${String(raw).padStart(8)} ${String(compressed).padStart(8)}, ${list.length} packages`);
