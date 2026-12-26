/** `invoke` of Tauri, for every command. On a phone it also takes what was saved to the place chosen for it. */
import { invoke as call, type InvokeArgs, type InvokeOptions } from "@tauri-apps/api/core";

/** Paths where the core writes, waiting for the command that does it. */
const waiting = new Set<string>();
export const expectFile = (path: string) => void waiting.add(path);

/** `path` itself, or a folder that something was written into. */
function writtenBy(args: InvokeArgs | undefined) {
  if (!waiting.size || !args || ArrayBuffer.isView(args)) return [];
  const texts: string[] = [];
  const read = (value: unknown, depth: number) => {
    if (typeof value === "string") texts.push(value);
    else if (value && typeof value === "object" && depth < 4 && !ArrayBuffer.isView(value)) Object.values(value).forEach((v) => read(v, depth + 1));
  };
  read(args, 0);
  return [...waiting].filter((path) => texts.some((s) => s === path || s.startsWith(`${path}/`)));
}
/** `written: false` gives up on it. */
export async function deliver(path: string, written: boolean) {
  if (waiting.delete(path)) await call("device_deliver", { path, written });
}

export async function invoke<T>(name: string, args?: InvokeArgs, options?: InvokeOptions): Promise<T> {
  const files = writtenBy(args);
  if (!files.length) return call<T>(name, args, options);
  let result: T;
  try {
    result = await call<T>(name, args, options);
  } catch (e) {
    // The error of the command matters more than an empty file left behind.
    await Promise.allSettled(files.map((path) => deliver(path, false)));
    throw e;
  }
  for (const path of files) await deliver(path, true);
  return result;
}
