import type { SingletonKind } from "./layout";

/**
 * Order of the pages in the rail and in the palette: first what connects and is watched, then what is
 * kept to be reused. `notes` is not a page: it switches the side bar.
 */
export const NAV_GROUPS: (SingletonKind | "notes")[][] = [
  ["deck", "terminals", "tunnels", "apis", "dashboards"],
  ["notes", "snippets", "credentials", "identities"],
];
/** About the app itself, at the bottom of the rail. */
export const NAV_SYSTEM: SingletonKind[] = ["sync", "settings"];
export const NAV_PAGES: SingletonKind[] = [...NAV_GROUPS.flat(), ...NAV_SYSTEM].filter((k) => k !== "notes");
