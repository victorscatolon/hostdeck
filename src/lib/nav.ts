import { useContainers } from "@/stores/containers";
import type { SingletonKind } from "./layout";
import { isAndroid } from "./platform";

/**
 * Order of the pages in the rail and in the palette: first what connects and is watched, then what is
 * kept to be reused. `notes` is not a page: it switches the side bar.
 */
export const NAV_GROUPS: (SingletonKind | "notes")[][] = [
  ["deck", "terminals", "tunnels", "containers", "apis", "dashboards", "boards", "git"],
  ["notes", "snippets", "credentials", "identities"],
];
/** About the app itself and who else uses it, at the bottom of the rail. */
export const NAV_SYSTEM: SingletonKind[] = ["agents", "sync", "settings"];
export const NAV_PAGES: SingletonKind[] = [...NAV_GROUPS.flat(), ...NAV_SYSTEM].filter((k) => k !== "notes");
/** Pages that only make sense with something found on the computer or on a host. */
export const pageAvailable = (kind: SingletonKind | "notes") => (kind !== "containers" || useContainers().available) && (kind !== "agents" || !isAndroid);
