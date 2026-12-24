import type { Host } from "@/ipc/bindings/Host";
import type { HostProtocol } from "@/ipc/bindings/HostProtocol";

/** Os hosts FTP só têm arquivos: nada de terminal, túnel, salto ou comando. */
export const isSsh = (host: Pick<Host, "protocol"> | undefined) => host?.protocol === "ssh";
export const HOST_PORT: Record<HostProtocol, number> = { ssh: 22, ftp: 21, ftps: 21, ftpsImplicit: 990 };
const SCHEME: Record<HostProtocol, string> = { ssh: "", ftp: "ftp://", ftps: "ftps://", ftpsImplicit: "ftps://" };

/** `usuario@servidor`, com o protocolo se não for SSH e a porta se não for a padrão. */
export function hostAddress(host: Host, user: string) {
  const port = host.port === HOST_PORT[host.protocol] ? "" : `:${host.port}`;
  return `${SCHEME[host.protocol]}${user && `${user}@`}${host.address}${port}`;
}
