/** Names of the engines, as the user knows the places. */
import { t } from "@/i18n";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import { useEntities } from "@/stores/entities";
import { sourceHostId } from "./engine";

export const ENGINE_NAMES = { docker: "Docker", podman: "Podman" };
export function placeName({ place }: ContainerSource): string {
  if (place.type === "local") return t("containers.local");
  return place.type === "wsl" ? place.distro : (useEntities().hostById.get(place.hostId)?.name ?? t("host.missing"));
}
export const sourceName = (source: ContainerSource) => `${placeName(source)} · ${ENGINE_NAMES[source.engine]}`;
export const sourceEnv = (source: ContainerSource) => useEntities().hostEnv(sourceHostId(source));
