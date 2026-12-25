/** Errors of the core that need more than the text of their code. */
import { t } from "@/i18n";
import type { AppError } from "@/ipc/bindings/AppError";
import { toAppError } from "@/lib/errors";
import { useUi } from "@/stores/ui";

const DETAILS = [
  "fileNotChosen", "scriptFailed", "noAddress", "responseGone", "tooLarge", "nameEmpty", "folderNotEmpty", "noRequests",
  "filePathVariable", "noFile", "unsupportedAuth", "signedAuth", "saveFirst",
  "unresolved", "streamClosed", "linkMissing", "linkOverlaps", "noCollection",
] as const;
type Detail = (typeof DETAILS)[number];
export const knownDetail = (error: AppError | null | undefined): Detail | null => DETAILS.find((d) => d === error?.detail) ?? null;

export function failApi(e: unknown) {
  const error = toAppError(e);
  const known = knownDetail(error);
  if (known) useUi().toast("error", t(`api.errors.${known}.title`), t(`api.errors.${known}.action`));
  else useUi().fail(error);
}
