export const METHODS = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "QUERY"] as const;
/** Token of RFC 9110. */
export const isMethod = (text: string) => /^[!#$%&'*+.^_`|~\w-]+$/.test(text);

const SHORT: Record<string, string> = { DELETE: "DEL", OPTIONS: "OPT", PATCH: "PATCH" };
/** At most five characters, for a column of fixed width. */
export function methodLabel(method: string, kind: "http" | "webSocket" | "grpc" = "http"): string {
  if (kind === "webSocket") return "WS";
  if (kind === "grpc") return "gRPC";
  const m = (method || "GET").toUpperCase();
  return SHORT[m] ?? m.slice(0, 5);
}
/** The colour only supports the text. Red is for danger and amber for production, so only DELETE is red; `--syn-keyword` is reddish in some themes. */
export function methodClass(method: string, kind: "http" | "webSocket" | "grpc" = "http"): string {
  if (kind !== "http") return "text-[var(--syn-type)]";
  switch ((method || "GET").toUpperCase()) {
    case "POST": return "text-[var(--syn-number)]";
    case "PUT": case "PATCH": return "text-[var(--syn-string)]";
    case "DELETE": return "text-danger";
    default: return "text-muted";
  }
}
