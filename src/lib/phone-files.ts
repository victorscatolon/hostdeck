/** Between the folder of the app, which is what the core sees of a phone, and the rest of the phone. */
import { t } from "@/i18n";
import type { FileRef } from "@/ipc/bindings/FileRef";
import { deliver } from "@/ipc/invoke";
import { isLive, useTransfers } from "@/stores/transfers";
import { useUi } from "@/stores/ui";
import { open, save, saveFolder } from "./dialog";
import type { DropItem } from "./file-drag";
import { baseName, joinPath } from "./paths";

const local = (path: string): FileRef => ({ side: { type: "local" }, path });

export async function bring(directory: boolean): Promise<DropItem[]> {
  const picked = (await open({ multiple: !directory, directory })) as string | string[] | null;
  return (picked === null ? [] : [picked].flat()).map((path) => ({ ref: local(path), name: baseName(path) }));
}

/** Goes through the queue of transfers, which shows the progress, and then to the place that was chosen. */
export async function take(items: { ref: FileRef; name: string; folder: boolean }[]) {
  const [first] = items;
  const single = items.length === 1 && !first.folder;
  const place = await (single ? save({ defaultPath: first.name }) : saveFolder());
  if (!place) return;
  const targets = items.map((i) => (single ? place : joinPath(place, i.name)));
  const transfers = useTransfers();
  try {
    await transfers.enqueue(items.map((i, n) => ({ source: i.ref, target: local(targets[n]), policy: "ask" })));
    await ended(targets);
  } catch (e) {
    await deliver(place, false).catch(() => undefined);
    throw e;
  }
  const failed = transfers.list.some((x) => targets.includes(x.target.path) && x.state !== "done");
  await deliver(place, !failed || !single);
  if (!failed) useUi().ok(t("device.taken"));
}
function ended(targets: string[]) {
  const transfers = useTransfers();
  const waiting = () => {
    const mine = transfers.list.filter((x) => targets.includes(x.target.path));
    return mine.length < targets.length || mine.some(isLive);
  };
  return new Promise<void>((resolve) => {
    const off = transfers.$subscribe(() => {
      if (waiting()) return;
      off();
      resolve();
    }, { flush: "sync" });
    if (!waiting()) {
      off();
      resolve();
    }
  });
}
