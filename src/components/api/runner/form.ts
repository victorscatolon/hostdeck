import type { ApiRunOptions } from "@/ipc/bindings/ApiRunOptions";

export type RunForm = Pick<ApiRunOptions, "environmentId" | "iterations" | "delayMs" | "dataPath" | "stopOnFailure" | "keepVariables">;
export const LIMITS = { iterations: [1, 10_000], delayMs: [0, 600_000] } as const;
