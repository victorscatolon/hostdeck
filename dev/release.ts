/**
 * Release steps used by `.github/workflows/release.yml`.
 *
 *   node dev/release.ts version               prints the version
 *   node dev/release.ts check                 fails if the version cannot be published
 *   node dev/release.ts notes                 prints its notes, from the changelog
 *   node dev/release.ts assets <in> <out>     prepares the files of the release from the built installers
 */
import { createHash, createPublicKey, verify } from "node:crypto";
import { copyFileSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const DOWNLOADS = "https://github.com/victorscatolon/portopus/releases/download";
const read = (path: string) => readFileSync(join(ROOT, path), "utf8").replaceAll("\r\n", "\n");

/** What each installer is called, the fixed name for links and the updater targets it serves. */
const KINDS: { match: RegExp; name?: string; targets: string[] }[] = [
  { match: /_x64-setup\.exe$/, name: "Portopus-windows-x64-setup.exe", targets: ["windows-x86_64", "windows-x86_64-nsis"] },
  { match: /_universal\.dmg$/, name: "Portopus-macos-universal.dmg", targets: [] },
  { match: /\.app\.tar\.gz$/, targets: ["darwin-aarch64", "darwin-x86_64", "darwin-aarch64-app", "darwin-x86_64-app"] },
  { match: /_amd64\.AppImage$/, name: "Portopus-linux-x64.AppImage", targets: ["linux-x86_64", "linux-x86_64-appimage"] },
  { match: /_amd64\.deb$/, name: "Portopus-linux-x64.deb", targets: ["linux-x86_64-deb"] },
  // The updater does not work on Android: the app tells about the new version and opens its page.
  { match: /_arm64\.apk$/, name: "Portopus-android-arm64.apk", targets: [] },
  { match: /\.x86_64\.rpm$/, name: "Portopus-linux-x64.rpm", targets: ["linux-x86_64-rpm"] },
];

/** The changelog section of a version, without its title. */
export function notesOf(changelog: string, version: string) {
  const start = changelog.split("\n").findIndex((l) => l.startsWith(`## [${version}]`));
  if (start < 0) return "";
  const lines = changelog.split("\n").slice(start + 1);
  const end = lines.findIndex((l) => l.startsWith("## ") || /^\[[^\]]+\]: /.test(l));
  return lines.slice(0, end < 0 ? undefined : end).join("\n").trim();
}

/** The app shows the notes as text: no Markdown marks and no line breaks in the middle of a sentence. */
export const plainNotes = (markdown: string) =>
  markdown
    .replace(/\n {2,}(?![-*] )/g, " ")
    .replace(/^#+ /gm, "")
    .replace(/\*\*(.+?)\*\*/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
    .replace(/\n{3,}/g, "\n\n");

/** Same check as the updater's: a signature from another key would leave every installed copy without updates. */
export function signedBy(pubkey: string, signature: string, data: Buffer) {
  const line = (text: string) => Buffer.from(Buffer.from(text.trim(), "base64").toString().split("\n")[1] ?? "", "base64");
  const key = line(pubkey);
  const sig = line(signature);
  if (key.length !== 42 || sig.length !== 74 || !key.subarray(2, 10).equals(sig.subarray(2, 10))) return false;
  const spki = Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), key.subarray(10)]);
  const message = sig.subarray(0, 2).toString() === "ED" ? createHash("blake2b512").update(data).digest() : data;
  return verify(null, message, createPublicKey({ key: spki, format: "der", type: "spki" }), sig.subarray(10));
}

const version = () => (JSON.parse(read("package.json")) as { version: string }).version;
const pubkey = () => (JSON.parse(read("src-tauri/tauri.release.conf.json")) as { plugins: { updater: { pubkey: string } } }).plugins.updater.pubkey;

function check() {
  const v = version();
  const problems: string[] = [];
  if (!/^\d+\.\d+\.\d+$/.test(v)) problems.push(`package.json: "${v}" is not X.Y.Z`);
  const cargo = /^\[workspace\.package\]\nversion = "([^"]+)"/m.exec(read("Cargo.toml"))?.[1];
  if (cargo !== v) problems.push(`Cargo.toml has ${cargo ?? "no version"}, package.json has ${v}`);
  if (!read("Cargo.lock").includes(`name = "portopus"\nversion = "${v}"`)) problems.push("Cargo.lock is out of date: run cargo update --workspace");
  if (!notesOf(read("CHANGELOG.md"), v)) problems.push(`CHANGELOG.md has no notes under "## [${v}]"`);
  if (pubkey().includes("FILL_IN_")) problems.push("tauri.release.conf.json has no public key: see docs/release.md");
  if (problems.length) throw new Error(`Version ${v} cannot be published:\n- ${problems.join("\n- ")}`);
  console.log(`Version ${v} is ready.`);
}

export function prepare(from: string, to: string, { version: v, notes, key }: { version: string; notes: string; key: string }) {
  const files = readdirSync(from, { recursive: true, withFileTypes: true }).filter((f) => f.isFile()).map((f) => join(f.parentPath, f.name));
  mkdirSync(to, { recursive: true });
  const platforms: Record<string, { signature: string; url: string }> = {};
  for (const { match, name, targets } of KINDS) {
    const found = files.filter((f) => match.test(f));
    if (found.length !== 1) throw new Error(`Expected one file for ${match.source}, found ${found.length}`);
    const [file] = found;
    const asset = basename(file).replaceAll(" ", ".");
    if (name && !asset.includes(v)) throw new Error(`${asset} is not version ${v}`);
    copyFileSync(file, join(to, asset));
    if (name) copyFileSync(file, join(to, name));
    if (!targets.length) continue;
    const signature = readFileSync(`${file}.sig`, "utf8").trim();
    if (!signedBy(key, signature, readFileSync(file))) throw new Error(`${asset}: the signature does not match the public key`);
    for (const target of targets) platforms[target] = { signature, url: `${DOWNLOADS}/v${v}/${asset}` };
  }
  writeFileSync(join(to, "latest.json"), JSON.stringify({ version: v, notes: plainNotes(notes), pub_date: new Date().toISOString(), platforms }, null, 2));
}

const COMMANDS: Record<string, (...args: string[]) => void> = {
  version: () => console.log(version()),
  check,
  notes: () => console.log(notesOf(read("CHANGELOG.md"), version())),
  assets: (from, to) => prepare(from, to, { version: version(), notes: notesOf(read("CHANGELOG.md"), version()), key: pubkey() }),
};
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [command = "", ...rest] = process.argv.slice(2);
  try {
    if (!Object.hasOwn(COMMANDS, command)) throw new Error("Usage: node dev/release.ts version | check | notes | assets <in> <out>");
    COMMANDS[command](...rest);
  } catch (e) {
    console.error(e instanceof Error ? e.message : e);
    process.exitCode = 1;
  }
}
