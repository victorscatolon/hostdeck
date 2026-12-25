/** Language of a code block by what is written after the fence. */
import { Language, LanguageDescription, LanguageSupport } from "@codemirror/language";
import { languageFor } from "@/lib/codemirror";

const ALIASES: Record<string, string> = {
  javascript: "js", node: "js", typescript: "ts", python: "py", python3: "py", shell: "sh", console: "sh", "shell-session": "sh", ksh: "sh", yaml: "yml", markdown: "md", docker: "dockerfile",
  mysql: "sql", mariadb: "sql", postgres: "sql", postgresql: "sql", pgsql: "sql", plsql: "sql", tsql: "sql", sqlite: "sql", jsonc: "json", json5: "json", base: "yml",
};
const KNOWN = new Set(
  "sql json yml js mjs cjs jsx ts tsx html htm vue css py php xml svg md sh bash zsh toml ini conf cnf env properties service nginx dockerfile".split(" "),
);
/** First word, without the attributes some programs write after it. */
export const fenceLanguage = (info: string) => /^[^\s{,]+/.exec(info.trim())?.[0].toLowerCase() ?? "";

const descriptions = new Map<string, LanguageDescription>();
export function codeLanguage(info: string): LanguageDescription | null {
  const word = fenceLanguage(info);
  const name = Object.hasOwn(ALIASES, word) ? ALIASES[word] : word;
  if (!KNOWN.has(name)) return null;
  let found = descriptions.get(name);
  if (!found) {
    const load = async () => {
      const ext = await languageFor(name === "dockerfile" || name === "nginx" ? name : `x.${name}`);
      if (ext instanceof LanguageSupport) return ext;
      if (ext instanceof Language) return new LanguageSupport(ext);
      throw new Error(`no language for ${name}`);
    };
    found = LanguageDescription.of({ name, load });
    descriptions.set(name, found);
  }
  return found;
}

export const isShell = (info: string) => ["bash", "sh", "shell", "zsh"].includes(fenceLanguage(info));
/** A request, as in `.http` files. */
export const isHttp = (info: string) => ["http", "rest"].includes(fenceLanguage(info));
export const isSql = (info: string) => {
  const word = fenceLanguage(info);
  return word === "sql" || ALIASES[word] === "sql";
};
