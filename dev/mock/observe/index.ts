/** Answers of the observability commands. `dashboards.ts` and `explore.ts` have the data. */
import type { ErrorCode } from "@/ipc/bindings/ErrorCode";
import type { EditableKind, EntityMap } from "@/ipc/commands";
import { dashboardCommands } from "./dashboards";
import { exploreCommands } from "./explore";

export interface ObserveContext {
  fail: (code: ErrorCode, message?: string, detail?: string | null) => never;
  connected: (hostId: string) => boolean;
  connect: (hostId: string) => Promise<void>;
  entities: () => { [K in EditableKind]: EntityMap[K][] };
}
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export type Commands = Record<string, (args: any) => unknown>;

export const observeMock = (context: ObserveContext): Commands => {
  const dashboards = dashboardCommands(context);
  return { ...dashboards, ...exploreCommands(context, dashboards) };
};
