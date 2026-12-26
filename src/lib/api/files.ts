/** Local files that a request reads. The core only reads, in a linked collection, those that were chosen here. */
import { open, type OpenDialogOptions } from "@/lib/dialog";
import type { ApiRequest } from "@/ipc/bindings/ApiRequest";
import { apiFilesAllow } from "@/ipc/commands";
import { failApi } from "./errors";

/** Empty when the dialog was closed, or when the core refused them. */
export async function pickFiles(collectionId: string, options: OpenDialogOptions): Promise<string[]> {
  try {
    const picked = (await open({ ...options, keep: true })) as string | string[] | null;
    const paths = picked === null ? [] : Array.isArray(picked) ? picked : [picked];
    if (paths.length) await apiFilesAllow(collectionId, paths);
    return paths;
  } catch (e) {
    failApi(e);
    return [];
  }
}

/** Part of the request where its files are chosen. */
export const filesSection = (request: ApiRequest): "service" | "body" => (request.kind === "grpc" ? "service" : "body");
