/** Remote desktops and terminal connections, which share one place in the side bar and one tree of groups. */
import { Cable, EthernetPort, Monitor } from "@lucide/vue";
import type { RemoteDesktop } from "@/ipc/bindings/RemoteDesktop";
import type { TerminalConnection } from "@/ipc/bindings/TerminalConnection";
import { DESKTOP_PORT, newTerminalConnection } from "./defaults";

export type RemoteItem = { id: string; name: string; groupId: string | null; sort: number; favorite: boolean } & (
  | { kind: "desktop"; value: RemoteDesktop }
  | { kind: "connection"; value: TerminalConnection }
);

export function remoteItems(desktops: RemoteDesktop[], connections: TerminalConnection[]): RemoteItem[] {
  const common = ({ id, name, groupId, sort, favorite }: RemoteDesktop | TerminalConnection) => ({ id, name, groupId, sort, favorite });
  return [
    ...desktops.map((value): RemoteItem => ({ ...common(value), kind: "desktop", value })),
    ...connections.map((value): RemoteItem => ({ ...common(value), kind: "connection", value })),
  ].sort((a, b) => a.name.localeCompare(b.name));
}

export const connectionIcon = (c: Pick<TerminalConnection, "kind"> | undefined) => (c?.kind === "serial" ? Cable : EthernetPort);
export const remoteIcon = (item: RemoteItem) => (item.kind === "desktop" ? Monitor : connectionIcon(item.value));

const LOOPBACK = "127.0.0.1";
/** The core also reads an empty address behind a host as the host itself. */
const target = (address: string, port: number) => `${address.includes(":") ? `[${address}]` : address || LOOPBACK}:${port}`;
export const desktopAddress = (d: RemoteDesktop) => target(d.address, d.port || DESKTOP_PORT[d.protocol]);
/** "115200 8N1" for a serial port, whose name is only known by each computer. */
export const connectionAddress = (c: TerminalConnection) =>
  c.kind === "serial" ? `${c.baudRate} ${c.dataBits}${c.parity[0].toUpperCase()}${c.stopBits}` : target(c.address, c.port);
export const remoteAddress = (item: RemoteItem) => (item.kind === "desktop" ? desktopAddress(item.value) : connectionAddress(item.value));

export const isPort = (n: number) => Number.isInteger(n) && n >= 1 && n <= 65535;
const isAddress = (address: string, hostId: string | null) => (address.trim() ? !/\s/.test(address.trim()) : !!hostId);

export const desktopErrors = (d: RemoteDesktop) => ({
  name: !d.name.trim(),
  address: !isAddress(d.address, d.hostId),
  port: !isPort(d.port),
  // Without a user, a Windows server refuses the login before showing anything.
  username: d.protocol === "rdp" && !d.username.trim(),
});
export const connectionErrors = (c: TerminalConnection) => ({
  name: !c.name.trim(),
  address: c.kind === "telnet" && !isAddress(c.address, c.hostId),
  port: c.kind === "telnet" && !isPort(c.port),
  baudRate: c.kind === "serial" && !(Number.isInteger(c.baudRate) && c.baudRate > 0 && c.baudRate <= 0xffff_ffff),
});

/** What the protocol does not have is not kept hidden. */
export const cleanDesktop = (d: RemoteDesktop): RemoteDesktop => ({
  ...d,
  name: d.name.trim(),
  address: d.address.trim() || LOOPBACK,
  username: d.username.trim(),
  ...(d.protocol === "rdp" ? { domain: d.domain.trim() } : { domain: "", audio: false }),
});
export function cleanConnection(c: TerminalConnection): TerminalConnection {
  const { hostId, address, port, baudRate, dataBits, stopBits, parity, flow } = newTerminalConnection();
  return {
    ...c,
    name: c.name.trim(),
    ...(c.kind === "serial" ? { hostId, address, port } : { address: c.address.trim() || LOOPBACK, baudRate, dataBits, stopBits, parity, flow }),
  };
}

/** Fills the form with a `.rdp` file, which knows nothing about how the entry is organised here. */
export const mergeRdp = (form: RemoteDesktop, { name, protocol, address, port, username, domain, clipboard, audio }: RemoteDesktop): RemoteDesktop => ({
  ...form,
  name: form.name.trim() || name || address,
  protocol,
  address,
  port: port || DESKTOP_PORT[protocol],
  username: username || form.username,
  domain: domain || form.domain,
  clipboard,
  audio,
});
