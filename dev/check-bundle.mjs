/** Proves that the simulator and remote code stay out of `dist/` and shows the bundle size. */
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";

const root = fileURLToPath(new URL("../dist/", import.meta.url));
const files = readdirSync(root, { recursive: true, withFileTypes: true })
  .filter((f) => f.isFile())
  .map((f) => join(f.parentPath, f.name))
  .map((path) => ({ name: relative(root, path).replaceAll("\\", "/"), data: readFileSync(path) }));
const text = (f) => f.data.toString("utf8");
const code = files.filter((f) => /\.(js|css|html)$/.test(f.name));

const problems = [];
for (const f of code) {
  // Marks that only exist in dev/mock.
  for (const mark of ["__mock", "shop.example.com", "K7QF-2M9D", "october-report", "Larkspur rollout", "a-shop", "TEA-250", "Lindqvist", "Search is slow on mobile"]) if (text(f).includes(mark)) problems.push(`${f.name}: contains the simulator (${mark})`);
  if (/\bnew Function\s*\(|(?<![\w$.])eval\s*\(/.test(text(f))) problems.push(`${f.name}: uses eval`);
  if (/(?<![)\w$])[\w$.]+\.(toString|valueOf|constructor|hasOwnProperty)=(?![=>])/.test(text(f).replaceAll(/configurable:!0\}\)\.\w+=/g, ""))) problems.push(`${f.name}: assignment that breaks with freezePrototype`);
  if (f.name.endsWith(".css") && /url\(\s*["']?(https?:)?\/\//.test(text(f))) problems.push(`${f.name}: remote resource`);
}
const html = text(files.find((f) => f.name === "index.html"));
if (/(src|href)="(https?:)?\/\//.test(html) || /<script(?![^>]*src=)/.test(html)) problems.push("index.html: inline script or remote resource");

const kb = (n) => `${(n / 1024).toFixed(1)} KB`;
const size = (list) => `${kb(list.reduce((a, f) => a + f.data.length, 0))} (gzip ${kb(list.reduce((a, f) => a + gzipSync(f.data).length, 0))})`;
const initial = files.filter((f) => html.includes(f.name));
console.log(`Initial: ${size(initial)} in ${initial.length} files`);
console.log(`JS total: ${size(files.filter((f) => f.name.endsWith(".js")))}`);
console.log(`CSS total: ${size(files.filter((f) => f.name.endsWith(".css")))}`);
console.log(`Fonts: ${size(files.filter((f) => f.name.endsWith(".woff2")))}`);
console.log(`dist/: ${kb(files.reduce((a, f) => a + f.data.length, 0))} in ${files.length} files`);
for (const p of problems) console.error(`ERROR ${p}`);
process.exitCode = problems.length ? 1 : 0;
