import type { FileRef } from "@/ipc/bindings/FileRef";
import type { FileSide } from "@/ipc/bindings/FileSide";

const isWindows = (path: string) => /^[A-Za-z]:|^\\\\/.test(path);

export function joinPath(dir: string, name: string): string {
  const sep = isWindows(dir) && dir.includes("\\") ? "\\" : "/";
  return dir.endsWith("/") || dir.endsWith("\\") ? dir + name : dir + sep + name;
}

export const baseName = (path: string) => path.replace(/[\\/]+$/, "").split(isWindows(path) ? /[\\/]/ : /\//).at(-1) ?? path;

export function dirName(path: string): string {
  const win = isWindows(path);
  const trimmed = path.replace(/[\\/]+$/, "");
  const at = win ? Math.max(trimmed.lastIndexOf("\\"), trimmed.lastIndexOf("/")) : trimmed.lastIndexOf("/");
  if (at < 0) return "/";
  if (win && at === 2) return trimmed.slice(0, 3);
  return trimmed.slice(0, at) || "/";
}

export interface Crumb {
  label: string;
  path: string;
}

export function crumbs(path: string): Crumb[] {
  const win = isWindows(path);
  const parts = path.split(win ? /[\\/]/ : /\//).filter(Boolean);
  const list: Crumb[] = [{ label: "/", path: "/" }];
  let current = "";
  for (const p of parts) {
    current = win ? (current ? joinPath(current, p) : `${p}\\`) : `${current}/${p}`;
    list.push({ label: p, path: current });
  }
  return list;
}

export const sideKey = (side: FileSide) => (side.type === "local" ? "local" : `remote:${side.hostId}`);
export const sameRef = (a: FileRef, b: FileRef) => sideKey(a.side) === sideKey(b.side) && a.path === b.path;

/** Uma pasta não pode ser copiada para dentro de si mesma. */
export function isInside(parent: string, child: string): boolean {
  const p = parent.replace(/[\\/]+$/, "");
  return child === p || child.startsWith(`${p}/`) || child.startsWith(`${p}\\`);
}

export function formatMode(mode: number): string {
  const bits = "rwxrwxrwx";
  let out = "";
  for (let i = 0; i < 9; i++) out += mode & (1 << (8 - i)) ? bits[i] : "-";
  const special = (at: number, bit: number, on: string, off: string) => {
    if (mode & bit) out = out.slice(0, at) + (out[at] === "x" ? on : off) + out.slice(at + 1);
  };
  special(2, 0o4000, "s", "S");
  special(5, 0o2000, "s", "S");
  special(8, 0o1000, "t", "T");
  return out;
}
export const octalMode = (mode: number) => mode.toString(8).padStart(3, "0");
