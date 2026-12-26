/** What the "+" of the tabs offers. */
import { Folder, Server, SquareTerminal } from "@lucide/vue";
import type { MenuItem } from "@/components/ui/types";
import { t } from "@/i18n";
import type { Host } from "@/ipc/bindings/Host";
import { useEntities } from "@/stores/entities";
import { useKeymap } from "@/stores/keymap";
import { openFiles, openHost, openLocalTerminal, profileMenu } from "./actions";
import { displayCombo } from "./combo";
import { isAndroid } from "./platform";

export function newTabItems(): MenuItem[] {
  const files: MenuItem = { label: t("files.title"), icon: Folder, run: () => openFiles(null) };
  // Without a local terminal, the hosts are what there is to open.
  if (isAndroid) {
    const favorites = (a: Host, b: Host) => Number(b.favorite) - Number(a.favorite) || a.name.localeCompare(b.name);
    const hosts = [...useEntities().lists.host].sort(favorites).slice(0, 12);
    return [
      ...hosts.map((host): MenuItem => ({ label: host.name, icon: Server, run: () => void openHost(host) })),
      ...(hosts.length ? [{ separator: true }] : []),
      files,
    ];
  }
  return [
    { label: t("actions.localTerminal"), icon: SquareTerminal, shortcut: displayCombo(useKeymap().combos.localTerminal), run: () => openLocalTerminal() },
    { separator: true },
    ...profileMenu(),
    { separator: true },
    files,
  ];
}
