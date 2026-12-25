import type { AppError } from "@/ipc/bindings/AppError";
import type { ErrorCode } from "@/ipc/bindings/ErrorCode";

export const ERROR_CODES = [
  "vaultLocked",
  "vaultExists",
  "vaultMissing",
  "wrongPassword",
  "corrupted",
  "notFound",
  "invalidInput",
  "conflict",
  "cancelled",
  "timeout",
  "rateLimited",
  "network",
  "authFailed",
  "hostKeyUnknown",
  "hostKeyChanged",
  "permissionDenied",
  "alreadyExists",
  "remoteChanged",
  "readOnly",
  "confirmationRequired",
  "database",
  "unsupported",
  "newerFormat",
  "io",
  "internal",
] as const satisfies readonly ErrorCode[];

const known = new Set<string>(ERROR_CODES);

/** Normalises any rejection (from the core, a Tauri plugin or a JS exception) into `AppError`. */
export function toAppError(e: unknown): AppError {
  if (typeof e === "object" && e !== null && "code" in e && known.has(String(e.code))) {
    const { message, detail } = e as Partial<AppError>;
    return { code: e.code as ErrorCode, message: message ?? "", detail: detail ?? null };
  }
  const message = e instanceof Error ? e.message : typeof e === "string" ? e : JSON.stringify(e);
  return { code: "internal", message, detail: null };
}

export const isCode = (e: unknown, code: ErrorCode) => toAppError(e).code === code;
