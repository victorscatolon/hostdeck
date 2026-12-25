import type { ApiFolder } from "@/ipc/bindings/ApiFolder";
import type { ApiSettings } from "@/ipc/bindings/ApiSettings";
import { folderPath } from "./tree";

export type Effective = { [K in keyof ApiSettings]-?: NonNullable<ApiSettings[K]> };
export const DEFAULT_SETTINGS: Effective = { followRedirects: true, maxRedirects: 10, keepMethod: false, timeoutMs: 30_000, httpVersion: "auto", cookies: true, encodeUrl: true };

/** What applies to a request that defines nothing: its folders from the inside out, the collection and the default. */
export function inheritedSettings(folderId: string | null, folders: readonly ApiFolder[], collection: ApiSettings): Effective {
  const out: Record<string, unknown> = { ...DEFAULT_SETTINGS };
  for (const level of [collection, ...folderPath(folders, folderId).map((f) => f.settings)]) for (const [k, v] of Object.entries(level)) if (v !== null) out[k] = v;
  return out as Effective;
}
