/** What the input editor of the terminal suggests for a command line. */
import type { ShellKind } from "@/ipc/bindings/ShellKind";
import type { CompletionSource } from "@/ipc/commands";

export interface Word {
  /** Without quotes. */
  text: string;
  /** Where it starts in the line, with the quotes. */
  from: number;
}

/** Words of the command under the end of the text: what comes after the last `|`, `;`, `&` or line break. */
export function currentCommand(text: string): Word[] {
  let words: Word[] = [];
  let word: Word | null = null;
  let quote = "";
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (quote) {
      if (c === quote) quote = "";
      else word!.text += c;
    } else if (c === "'" || c === '"') {
      word ??= { text: "", from: i };
      quote = c;
    } else if (/[|;&\n(]/.test(c)) {
      words = [];
      word = null;
    } else if (/\s/.test(c)) {
      if (word) words.push(word);
      word = null;
    } else {
      word ??= { text: "", from: i };
      word.text += c;
    }
  }
  return [...words, word ?? { text: "", from: text.length }];
}

const list = (text: string) => text.split(" ");
const PACKAGE = list("add audit build ci dev exec info init install link list outdated pack publish remove run start test uninstall update why");
/** Second word of the commands that are typed the most. */
const SUBCOMMANDS: Record<string, string[]> = {
  git: list("add bisect blame branch checkout cherry-pick clean clone commit config describe diff fetch grep init log merge mv pull push rebase reflog remote reset restore revert rm show stash status submodule switch tag worktree"),
  npm: PACKAGE,
  pnpm: PACKAGE,
  yarn: PACKAGE,
  bun: PACKAGE,
  cargo: list("add bench build check clean clippy doc fix fmt init install metadata new publish remove run search test tree update"),
  docker: list("build compose container cp exec image images info inspect kill login logs network ps pull push restart rm rmi run start stats stop system tag top volume"),
  kubectl: list("apply attach config cp create delete describe diff edit exec explain expose get label logs patch port-forward rollout run scale top wait"),
  systemctl: list("daemon-reload disable enable is-active list-timers list-units reload restart start status stop"),
  gh: list("api auth browse issue pr release repo run search status workflow"),
  winget: list("export import install list search show source uninstall upgrade"),
};
SUBCOMMANDS["docker compose"] = list("build config down exec images logs ps pull push restart rm run start stop top up");
const BUILTIN: Partial<Record<ShellKind, string[]>> = {
  powerShell: list("cat cd clear Copy-Item cp Get-ChildItem Get-Command Get-Content Get-Help Get-Process Get-Service ls mkdir Move-Item mv New-Item pwd Remove-Item Restart-Service rm Select-String Set-Location Start-Process Stop-Process Test-Path"),
  cmd: list("cd cls copy del dir echo mkdir move rename rmdir set start type"),
};
const POSIX = list("alias awk cat cd chmod chown clear cp curl cut df diff du echo env exit export find grep head history kill less ln ls make man mkdir mv nano ps pwd rm rsync scp sed sort source ssh sudo tail tar tee top touch tr uniq unzip vim wc which xargs zip");
const PREFIXES = new Set(["sudo", "time", "nohup", "env", "exec", "command"]);
const FOLDER_ONLY = new Set(["cd", "pushd", "set-location", "sl", "rmdir"]);
const WITH_BRANCH = new Set(list("branch checkout cherry-pick diff log merge pull push rebase reset revert show switch"));

export interface Plan {
  word: Word;
  /** Known words that fit. */
  fixed: string[];
  /** What to ask the core, in order. */
  ask: CompletionSource[];
}

export function planCompletion(line: string, shell: ShellKind): Plan {
  const words = currentCommand(line);
  while (words.length > 1 && PREFIXES.has(words[0].text)) words.shift();
  const word = words[words.length - 1];
  const before = words.slice(0, -1).map((w) => w.text);
  const starting = (all: string[]) => all.filter((x) => x.toLowerCase().startsWith(word.text.toLowerCase()) && x !== word.text);
  const isPath = /[\\/~]|^\.\.?$/.test(word.text);
  if (!before.length) {
    if (isPath) return { word, fixed: [], ask: ["path"] };
    return { word, fixed: starting([...(BUILTIN[shell] ?? POSIX), ...Object.keys(SUBCOMMANDS).filter((k) => !k.includes(" "))]), ask: ["command"] };
  }
  const command = before[0].toLowerCase().replace(/^.*[\\/]|\.exe$/g, "");
  if (FOLDER_ONLY.has(command)) return { word, fixed: [], ask: ["folder"] };
  const known = Object.hasOwn(SUBCOMMANDS, before.join(" ")) ? SUBCOMMANDS[before.join(" ")] : before.length === 1 && Object.hasOwn(SUBCOMMANDS, command) ? SUBCOMMANDS[command] : [];
  const fixed = isPath ? [] : starting(known);
  if (command === "git" && before.length > 1 && WITH_BRANCH.has(before[1])) return { word, fixed, ask: ["branch", "path"] };
  return { word, fixed, ask: fixed.length ? [] : ["path"] };
}

/** Quotes a suggested path when the shell needs it. */
export function quoteFor(shell: ShellKind, path: string): string {
  if (/^[\p{L}\p{N}_.:\\/~+@%=-]+$/u.test(path)) return path;
  if (shell === "cmd") return `"${path}"`;
  if (shell === "powerShell") return `'${path.replaceAll("'", "''")}'`;
  const quote = (s: string) => `'${s.replaceAll("'", String.raw`'\''`)}'`;
  // The shell only knows `~` outside the quotes.
  return path.startsWith("~/") ? `~/${quote(path.slice(2))}` : quote(path);
}

/** The most recent command that starts with what was typed. */
export const suggestion = (typed: string, history: readonly string[]) =>
  typed.trim() && !typed.includes("\n") ? (history.find((h) => h.length > typed.length && h.startsWith(typed))?.slice(typed.length) ?? "") : "";
