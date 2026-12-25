/** Which engine is on screen. Pure: the names and the state of the hosts are in `labels.ts` and in the store. */
import type { ContainerEngineInfo } from "@/ipc/bindings/ContainerEngineInfo";
import type { ContainerSource } from "@/ipc/bindings/ContainerSource";
import type { TerminalSource } from "@/ipc/commands";

/** Identity of an engine: there is at most one of each kind per place. */
export function sourceKey({ place, engine }: ContainerSource): string {
  const at = place.type === "wsl" ? place.distro : place.type === "host" ? place.hostId : "";
  return JSON.stringify([place.type, at, engine]);
}
export const sameSource = (a: ContainerSource, b: ContainerSource) => sourceKey(a) === sourceKey(b);
export const sourceHostId = ({ place }: ContainerSource) => (place.type === "host" ? place.hostId : null);
/** Host that a terminal goes through, if any. */
export const terminalHostId = (source: TerminalSource) => (source.type === "ssh" ? source.hostId : source.type === "container" ? sourceHostId(source.source) : null);

export interface EngineChoice {
  source: ContainerSource;
  /** Chosen by the user, or already used: it does not change by itself any more. */
  fixed: boolean;
}
/**
 * What to show without a choice: the first engine that is ready. An engine that was used stays, even if it stops or goes away:
 * changing under the pointer could send an action to another machine.
 */
export function chooseEngine(engines: readonly ContainerEngineInfo[], before: EngineChoice | null): EngineChoice | null {
  if (before?.fixed) return before;
  const ready = engines.find((e) => e.state === "ready");
  if (ready) return { source: ready.source, fixed: true };
  if (before && engines.some((e) => sameSource(e.source, before.source))) return before;
  return engines.length ? { source: engines[0].source, fixed: false } : null;
}
/** Engine of a host, the ready one first. */
export function engineOfHost(engines: readonly ContainerEngineInfo[], hostId: string): ContainerEngineInfo | undefined {
  const own = engines.filter((e) => sourceHostId(e.source) === hostId);
  return own.find((e) => e.state === "ready") ?? own[0];
}

export type StartHelp = { type: "desktop" } | { type: "command"; command: string };
/** How the user starts an engine that is stopped. The app only shows it. */
export function startHelp({ place, engine }: ContainerSource, desktop: boolean): StartHelp {
  const linux = place.type !== "local" || !desktop;
  if (engine === "docker") return linux ? { type: "command", command: "sudo systemctl start docker" } : { type: "desktop" };
  return { type: "command", command: linux ? "systemctl --user enable --now podman.socket" : "podman machine start" };
}
