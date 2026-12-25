import type { ErrorGroup } from "@/ipc/bindings/ErrorGroup";
import type { SourceRef } from "@/ipc/bindings/SourceRef";
import type { TimeRange } from "@/ipc/bindings/TimeRange";

/** One screen of an investigation, on top of the one it came from. */
export type Step =
  | { type: "error"; source: SourceRef; group: ErrorGroup; range: TimeRange }
  | { type: "trace"; source: SourceRef; traceId: string; range: TimeRange; service: string }
  /** The moments are the ends of the trace, or the instant of the error. */
  | { type: "logs"; source: SourceRef; traceId: string | null; service: string; fromMs: number; toMs: number };
