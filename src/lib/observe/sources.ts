/** Names of what can be queried, for titles, pickers and results. */
import { t } from "@/i18n";
import type { Environment } from "@/ipc/bindings/Environment";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import { useEntities } from "@/stores/entities";

export const sameSource = (a: SourceRef | null, b: SourceRef | null) => JSON.stringify(a) === JSON.stringify(b);

/** `null` when the record was deleted. */
export function sourceName(ref: SourceRef | null): string | null {
  const entities = useEntities();
  if (!ref) return null;
  if (ref.type === "source") return entities.sourceById.get(ref.sourceId)?.name ?? null;
  if (ref.type === "host") return entities.hostById.get(ref.hostId)?.name ?? null;
  return entities.dbById.get(ref.connectionId)?.name ?? null;
}

export function sourceEnv(ref: SourceRef | null): Environment {
  const entities = useEntities();
  if (!ref) return "none";
  if (ref.type === "source") return entities.sourceById.get(ref.sourceId)?.environment ?? "none";
  return ref.type === "host" ? entities.hostEnv(ref.hostId) : entities.dbEnv(ref.connectionId);
}

/** SSH host whose connection the source uses. */
export function sourceHost(ref: SourceRef | null): string | null {
  const entities = useEntities();
  if (!ref) return null;
  if (ref.type === "host") return ref.hostId;
  return (ref.type === "source" ? entities.sourceById.get(ref.sourceId)?.hostId : entities.dbById.get(ref.connectionId)?.hostId) ?? null;
}

export const sourceTitle = (ref: SourceRef | null) => sourceName(ref) ?? t("observe.source.missing");
