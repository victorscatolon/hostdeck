/**
 * Writes the licences of everything that goes inside the installers to `src/generated/third-party-notices.txt`, which the
 * app shows under Preferences > About. `pnpm tauri build` runs it; a dependency without a licence text fails the build.
 */
import { execSync } from "node:child_process";
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../", import.meta.url));
const OUT = join(ROOT, "src/generated/third-party-notices.txt");
const TARGETS = ["x86_64-pc-windows-msvc", "x86_64-apple-darwin", "aarch64-apple-darwin", "x86_64-unknown-linux-gnu", "aarch64-linux-android"];
const LICENCE_FILE = /^(licen[cs]es?|copying|notice|copyright|unlicense)([-_. ].*)?$/i;
const NOT_TEXT = /\.(rs|js|ts|json|toml|html|tmpl|spdx)$/i;
const SKIPPED_DIRS = new Set(["node_modules", "target", "tests", "test", "examples", "benches", "fuzz", "docs"]);

/** Packages published without the licence text; it comes from their repository. Keyed by a pattern on the name. */
const UPSTREAM = [
  [/^(objc2(-.+)?|block2|dispatch2)$/, "objc2.txt"],
  [/^(russh(-.+)?|pageant)$/, "russh.txt"],
  [/^webview2-com(-.+)?$/, "webview2.txt"],
  [/^dlopen2(_derive)?$/, "dlopen2.txt"],
  [/^ts-rs(-macros)?$/, "ts-rs.txt"],
  [/^alloc-stdlib$/, "alloc-stdlib.txt"],
  [/^clipboard-win$/, "clipboard-win.txt"],
  [/^mac-notification-sys$/, "mac-notification-sys.txt"],
  [/^delegate$/, "delegate.txt"],
  [/^libappindicator-sys$/, "libappindicator.txt"],
  [/^selectors$/, "mpl-2.0.txt"],
  [/^@tauri-apps\/plugin-/, "tauri-plugins.txt"],
  [/^@vue\/devtools-api$/, "vue-devtools.txt"],
  // `mongocrypt` is only in the lock file, for a feature that is off.
  [/^(mongodb(-internal-macros)?|mongocrypt(-sys)?)$/, "mongodb.txt"],
  [/^tiberius-macros$/, "tiberius.txt"],
  [/^railroad-diagrams$/, "cc0-1.0.txt"],
  [/^asn1-rs-impl$/, "asn1-rs.txt"],
  [/^jsonschema-/, "jsonschema.txt"],
  [/^p12-keystore$/, "p12-keystore.txt"],
  [/^rquickjs-(core|macro)$/, "rquickjs.txt"],
  [/^(uuid-simd|vsimd)$/, "nugine-simd.txt"],
  [/^(ironrdp(-.+)?|winscard)$/, "devolutions.txt"],
  // Licensed under MIT or Apache-2.0, as chosen here.
  [/^(jni(-.+)?|ndk(-.+)?|rustls-platform-verifier-android)$/, "apache-2.0.txt"],
];

/** Libraries of the Android app that are not crates, from `src-tauri/gen/android`. All of them are Apache-2.0. */
const ANDROID = [
  ["AndroidX", "https://github.com/androidx/androidx"],
  ["Material Components for Android", "https://github.com/material-components/material-components-android"],
  ["Kotlin standard library", "https://github.com/JetBrains/kotlin"],
  ["Jackson", "https://github.com/FasterXML/jackson"],
];

const read = (path) => readFileSync(path, "utf8").replaceAll("\r\n", "\n").trim();
const run = (command) => execSync(command, { cwd: ROOT, encoding: "utf8", maxBuffer: 1 << 28 });

/** Files named after a licence, and everything inside a `LICENSES` folder. */
function licenceFiles(dir, inside = false) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((f) => {
    const path = join(dir, f.name);
    if (f.isDirectory()) return SKIPPED_DIRS.has(f.name) || f.name.startsWith(".") ? [] : licenceFiles(path, inside || /^licen[cs]es$/i.test(f.name));
    return (inside || LICENCE_FILE.test(f.name)) && !NOT_TEXT.test(f.name) ? [path] : [];
  });
}

/** With a choice of licences that includes MIT, only its text and the notices matter. */
function chosen(files, licence) {
  const choice = !/\bAND\b/.test(licence) && /\bOR\b|\//.test(licence) && /\bMIT\b/.test(licence);
  const name = (f) => f.split(/[\\/]/).at(-1);
  if (!choice || !files.some((f) => /mit/i.test(name(f)))) return files;
  return files.filter((f) => !/apache|zlib|unlicense|bsl|boost|bsd|cc0|isc/i.test(name(f)));
}

/** What the app links to on any of the systems: normal dependencies, without what only procedural macros use. */
function crates() {
  const found = new Map();
  for (const target of TARGETS) {
    const meta = JSON.parse(run(`cargo metadata --format-version 1 --locked --filter-platform ${target}`));
    const packages = new Map(meta.packages.map((p) => [p.id, p]));
    const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
    const pending = meta.packages.filter((p) => p.name === "portopus").map((p) => p.id);
    const seen = new Set();
    while (pending.length) {
      const id = pending.pop();
      if (seen.has(id)) continue;
      seen.add(id);
      const p = packages.get(id);
      // Without a source, it is ours, except for the patched copies in `vendor`.
      if (p.source || /[\\/]vendor[\\/]/.test(p.manifest_path)) found.set(id, p);
      if (p.targets.some((t) => t.kind.includes("proc-macro"))) continue;
      for (const d of nodes.get(id).deps) if (d.dep_kinds.some((k) => k.kind === null)) pending.push(d.pkg);
    }
  }
  return [...found.values()].map((p) => ({
    name: p.name,
    version: p.version,
    licence: p.license ?? "see text",
    url: `https://crates.io/crates/${p.name}/${p.version}`,
    dir: dirname(p.manifest_path),
  }));
}

function npmPackages() {
  const listed = Object.values(JSON.parse(run("pnpm licenses list --prod --json"))).flat();
  // The generated CSS contains Tailwind's reset.
  const tailwind = join(ROOT, "node_modules/tailwindcss");
  return [
    ...listed.flatMap((p) => p.paths.map((dir, i) => ({ name: p.name, version: p.versions[i], licence: p.license, dir }))),
    { name: "tailwindcss", version: JSON.parse(read(join(tailwind, "package.json"))).version, licence: "MIT", dir: tailwind },
  ].map((p) => ({ ...p, url: `https://www.npmjs.com/package/${p.name}/v/${p.version}` }));
}

const texts = new Map();
const missing = [];
function add(item, text) {
  const key = text.replace(/\s+/g, " ").toLowerCase();
  if (!texts.has(key)) texts.set(key, { text, items: [] });
  texts.get(key).items.push(item);
}
const packages = [...crates(), ...npmPackages()].sort((a, b) => a.name.localeCompare(b.name, "en") || a.version.localeCompare(b.version, "en"));
for (const p of packages) {
  const files = chosen(licenceFiles(p.dir), p.licence);
  const upstream = UPSTREAM.find(([name]) => name.test(p.name));
  if (files.length) new Set(files.map(read)).forEach((text) => text && add(p, text));
  else if (upstream) add(p, read(join(ROOT, "dev/notices", upstream[1])));
  else missing.push(`${p.name} ${p.version} (${p.licence}) ${p.url}`);
}
if (missing.length) {
  console.error(`No licence text for:\n  ${missing.join("\n  ")}\nAdd it to dev/notices/ and to UPSTREAM in dev/notices.mjs.`);
  process.exit(1);
}
// Libraries the scripts of the API client can use, bundled by `dev/script-libs`.
for (const { text, ...item } of JSON.parse(read(join(ROOT, "crates/script/js/licences.json")))) add(item, text);
add({ name: "Rust standard library", version: "", licence: "MIT OR Apache-2.0", url: "https://github.com/rust-lang/rust" }, read(join(ROOT, "dev/notices/rust.txt")));

for (const [name, url] of ANDROID) add({ name, version: "", licence: "Apache-2.0", url }, read(join(ROOT, "dev/notices/apache-2.0.txt")));

const line = "=".repeat(80);
const intro = `Portopus includes the third-party software and fonts below. Each text applies to the
components listed above it. Their source code is at the addresses shown.

The Linux AppImage also carries system libraries, such as GTK and WebKitGTK (LGPL).
They are the unmodified packages of the Ubuntu version it was built on, whose source
code is at https://packages.ubuntu.com, and they can be replaced by your own copies.`;
const blocks = [...texts.values()].map(({ text, items }) => {
  const list = items.map((p) => `${[p.name, p.version].filter(Boolean).join(" ")} (${p.licence})\n  ${p.url}`).join("\n");
  return `${line}\n${list}\n${line}\n\n${text}`;
});
mkdirSync(dirname(OUT), { recursive: true });
writeFileSync(OUT, `${[intro, ...blocks].join("\n\n")}\n`);
console.log(`${packages.length} components, ${texts.size} texts, ${Math.round(readFileSync(OUT).length / 1024)} KB`);
