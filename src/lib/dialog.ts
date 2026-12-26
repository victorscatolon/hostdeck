/**
 * Dialogs that choose files. On a phone the system gives documents instead of paths, so what is opened is copied into the app,
 * and what is saved is written there first and delivered afterwards, by `ipc/invoke.ts`.
 */
import { open as nativeOpen, save as nativeSave, type OpenDialogOptions, type OpenDialogReturn, type SaveDialogOptions } from "@tauri-apps/plugin-dialog";
import { devicePick, devicePickSave } from "@/ipc/commands";
import { deliver, expectFile } from "@/ipc/invoke";
import { toAppError } from "./errors";
import { baseName } from "./paths";
import { isAndroid } from "./platform";

export type { OpenDialogOptions } from "@tauri-apps/plugin-dialog";

/** `keep`: the path is saved in a record, so on a phone the copy must not be a temporary one. */
type Options = OpenDialogOptions & { keep?: boolean };

export async function open<T extends Options>({ keep = false, ...options }: T): Promise<OpenDialogReturn<T>> {
  if (!isAndroid) return nativeOpen(options);
  try {
    const paths = await devicePick({ multiple: options.multiple ?? false, directory: options.directory ?? false, keep });
    return (options.multiple ? paths : (paths[0] ?? null)) as OpenDialogReturn<T>;
  } catch (e) {
    if (toAppError(e).code === "cancelled") return null;
    throw e;
  }
}

async function target(name: string, directory: boolean) {
  const path = await devicePickSave(name, directory);
  if (path !== null) expectFile(path);
  return path;
}
export const save = (options: SaveDialogOptions) => (isAndroid ? target(baseName(options.defaultPath ?? "file"), false) : nativeSave(options));
/** A folder where a command writes several files. */
export const saveFolder = (title?: string) => (isAndroid ? target("folder", true) : nativeOpen({ directory: true, multiple: false, title }));

/** The file will not be written after all: nothing empty is left behind. */
export const abandon = (path: string) => deliver(path, false).catch(() => undefined);

/** Where something was saved, to be shown. The path inside the app means nothing to anyone. */
export const shownPath = (path: string) => (isAndroid ? undefined : path);
