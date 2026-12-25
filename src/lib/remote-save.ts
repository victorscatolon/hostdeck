/** Saving a terminal connection: the entry syncs, the serial port does not. */
import type { SerialPort } from "@/ipc/bindings/SerialPort";
import type { TerminalConnection } from "@/ipc/bindings/TerminalConnection";
import { serialPortSet } from "@/ipc/commands";
import { useEntities } from "@/stores/entities";
import { t } from "@/i18n";
import { cleanConnection } from "./remote";

/** `port` is `undefined` when the one already chosen is not known, and stays as it is. */
export async function saveConnection(form: TerminalConnection, port: string | undefined) {
  const saved = await useEntities().save("terminalConnection", cleanConnection(form));
  // Trying again after a failure below must not create a second entry.
  form.id = saved.id;
  if (saved.kind === "serial" && port !== undefined) await serialPortSet(saved.id, port.trim() || null);
}

/** `found` is `null` while looking. A chosen port that is unplugged stays in the list. */
export const portOptions = (found: SerialPort[] | null, chosen: string) => [
  { value: "", label: t(found ? "remote.connection.portNone" : "remote.connection.portLoading") },
  ...(found ?? []).map(({ name, description }) => ({ value: name, label: description ? `${name} · ${description}` : name })),
  ...(chosen && !found?.some((p) => p.name === chosen) ? [{ value: chosen, label: found ? t("remote.connection.portAway", { name: chosen }) : chosen }] : []),
];
