/** What goes into a terminal when something is pasted or dropped on it. */

import type { ShellKind } from "@/ipc/bindings/ShellKind";

// eslint-disable-next-line no-control-regex
const CONTROL = /[\x00-\x1f\x7f]/;
const WINDOWS_PATH = /^(?:[a-z]:[\\/]|\\\\)/i;

/** Quotes a path only when a shell needs it. PowerShell, cmd and POSIX shells take the result. */
export function quotePath(path: string): string {
  if (WINDOWS_PATH.test(path)) {
    if (/^[\p{L}\p{N}_.:\\/~+-]+$/u.test(path)) return path;
    // PowerShell expands `$` and the backtick inside double quotes.
    return /[$`]/.test(path) ? `'${path.replaceAll("'", "''")}'` : `"${path}"`;
  }
  return /^[\p{L}\p{N}_./+:@%-]+$/u.test(path) ? path : `'${path.replaceAll("'", String.raw`'\''`)}'`;
}

/** A path of Windows as a shell of another kind knows it. */
export function pathFor(shell: ShellKind | null, path: string): string {
  if (shell !== "wsl" || !/^[a-z]:[\\/]/i.test(path)) return path;
  return `/mnt/${path[0].toLowerCase()}/${path.slice(3).replaceAll("\\", "/")}`;
}
/** Bash eats the backslashes outside quotes. */
const quoteIn = (shell: ShellKind | null) => (path: string) =>
  shell === "bash" && WINDOWS_PATH.test(path) ? `'${path.replaceAll("'", String.raw`'\''`)}'` : quotePath(path);

/** A name with a line break could run what comes after it, so it stays out. */
export const pastedPaths = (paths: string[], shell: ShellKind | null = null) =>
  paths
    .filter((p) => p && !CONTROL.test(p))
    .map((p) => pathFor(shell, p))
    .map(quoteIn(shell))
    .join(" ");

/**
 * With bracketed paste the program knows where the text ends and does not run it line by line. The text itself must not be
 * able to end it early.
 */
export const bracketed = (text: string) => text.replaceAll("\x1b", "");
