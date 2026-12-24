/** Which logo stands for a host's system or a database's engine. */
import type { DbDriver } from "@/ipc/bindings/DbDriver";
import { BRANDS, type Brand } from "./brand-icons";

/** IDs of `os-release` that share the logo of another system. */
const ALIASES: Record<string, Brand> = {
  redhat: "rhel",
  "opensuse-leap": "opensuse",
  "opensuse-tumbleweed": "opensuse",
  "opensuse-microos": "opensuse",
  sled: "sles",
  sles_sap: "sles",
  "manjaro-arm": "manjaro",
  archarm: "arch",
  pve: "proxmox",
};
/** What `uname` reports for systems that are not Linux and have no logo here. */
const NOT_LINUX = ["openbsd", "dragonfly", "sunos", "aix", "hp-ux"];

export function osBrand(os: string | null): Brand | null {
  if (!os) return null;
  if (os in ALIASES) return ALIASES[os];
  if (os in BRANDS) return os as Brand;
  // An unknown `os-release` ID is still a Linux distribution.
  return NOT_LINUX.includes(os) ? null : "linux";
}
export const osName = (os: string | null): string | null => {
  const brand = osBrand(os);
  return brand === null || (brand === "linux" && os !== "linux") ? os : BRANDS[brand].title;
};
export const dbBrand = (driver: DbDriver): Brand => driver;

/** Black or white, whichever reads better on the brand colour. */
export function onBrand(color: string): string {
  const [r, g, b] = [1, 3, 5].map((i) => Number.parseInt(color.slice(i, i + 2), 16));
  return (r * 299 + g * 587 + b * 114) / 1000 > 165 ? "#14181a" : "#ffffff";
}
