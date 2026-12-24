/** Prova que o simulador e código remoto não entram em `dist/` e mostra o tamanho do bundle. */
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
  // Marcas que só existem em dev/mock.
  for (const mark of ["__mock", "loja.exemplo.com.br", "K7QF-2M9D", "relatorio-outubro"]) if (text(f).includes(mark)) problems.push(`${f.name}: contém o simulador (${mark})`);
  if (/\bnew Function\s*\(|(?<![\w$.])eval\s*\(/.test(text(f))) problems.push(`${f.name}: usa eval`);
  if (/(?<![)\w$])[\w$.]+\.(toString|valueOf|constructor|hasOwnProperty)=(?![=>])/.test(text(f).replaceAll(/configurable:!0\}\)\.\w+=/g, ""))) problems.push(`${f.name}: atribuição que quebra com freezePrototype`);
  if (f.name.endsWith(".css") && /url\(\s*["']?(https?:)?\/\//.test(text(f))) problems.push(`${f.name}: recurso remoto`);
}
const html = text(files.find((f) => f.name === "index.html"));
if (/(src|href)="(https?:)?\/\//.test(html) || /<script(?![^>]*src=)/.test(html)) problems.push("index.html: script embutido ou recurso remoto");

const kb = (n) => `${(n / 1024).toFixed(1)} KB`;
const size = (list) => `${kb(list.reduce((a, f) => a + f.data.length, 0))} (gzip ${kb(list.reduce((a, f) => a + gzipSync(f.data).length, 0))})`;
const initial = files.filter((f) => html.includes(f.name));
console.log(`Inicial: ${size(initial)} em ${initial.length} arquivos`);
console.log(`JS total: ${size(files.filter((f) => f.name.endsWith(".js")))}`);
console.log(`CSS total: ${size(files.filter((f) => f.name.endsWith(".css")))}`);
console.log(`Fontes: ${size(files.filter((f) => f.name.endsWith(".woff2")))}`);
console.log(`dist/: ${kb(files.reduce((a, f) => a + f.data.length, 0))} em ${files.length} arquivos`);
for (const p of problems) console.error(`ERRO ${p}`);
process.exitCode = problems.length ? 1 : 0;
