import type { Host } from "@/ipc/bindings/Host";
import type { HostProtocol } from "@/ipc/bindings/HostProtocol";

/** FTP hosts only have files: no terminal, tunnel, jump or command. */
export const isSsh = (host: Pick<Host, "protocol"> | undefined) => host?.protocol === "ssh";
export const HOST_PORT: Record<HostProtocol, number> = { ssh: 22, ftp: 21, ftps: 21, ftpsImplicit: 990 };
const SCHEME: Record<HostProtocol, string> = { ssh: "", ftp: "ftp://", ftps: "ftps://", ftpsImplicit: "ftps://" };

/** `user@server`, with the protocol if it is not SSH and the port if it is not the default. */
export function hostAddress(host: Host, user: string) {
  const port = host.port === HOST_PORT[host.protocol] ? "" : `:${host.port}`;
  return `${SCHEME[host.protocol]}${user && `${user}@`}${host.address}${port}`;
}
