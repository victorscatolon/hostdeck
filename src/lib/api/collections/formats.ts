import type { ApiFormat } from "@/ipc/bindings/ApiFormat";
import type { ApiImportSource } from "@/ipc/bindings/ApiImportSource";

/** Names of the formats, which are the same in every language. */
export const FORMAT_NAMES: Record<ApiFormat, string> = {
  postman21: "Postman v2.1",
  postman20: "Postman v2.0",
  postman3: "Postman v3",
  postmanEnvironment: "Postman environment",
  postmanGlobals: "Postman globals",
  openapi30: "OpenAPI 3.0",
  openapi31: "OpenAPI 3.1",
  openapi32: "OpenAPI 3.2",
  swagger20: "Swagger 2.0",
  curl: "cURL",
  har: "HAR",
  insomnia4: "Insomnia v4",
  insomnia5: "Insomnia v5",
  openCollection: "OpenCollection",
  bruno: "Bruno",
  httpFile: ".http",
  hoppscotch: "Hoppscotch",
  thunderClient: "Thunder Client",
  httpEnvironment: "http-client.env.json",
  dotenv: ".env",
};
export interface ExportFormat {
  format: ApiFormat;
  /** Without an extension, the format is a folder. */
  extension: string | null;
}
export const EXPORT_FORMATS: ExportFormat[] = [
  { format: "postman21", extension: "postman_collection.json" },
  { format: "postman3", extension: null },
  { format: "openapi31", extension: "openapi.yaml" },
  { format: "openCollection", extension: null },
  { format: "httpFile", extension: "http" },
  { format: "har", extension: "har" },
];
export const IMPORT_EXTENSIONS = ["json", "yaml", "yml", "har", "bru", "http", "rest", "txt", "env"];

/** What was pasted or typed: an address alone is read from there; the rest is the content itself. */
export function sourceOf(text: string): ApiImportSource | null {
  const value = text.trim();
  if (!value) return null;
  return /^https?:\/\/\S+$/i.test(value) ? { type: "url", value } : { type: "text", value: text };
}
/** Name accepted by every system. */
export const fileName = (name: string) => name.replace(/[<>:"/\\|?*\p{Cc}]/gu, "_").replace(/^[. ]+|[. ]+$/g, "") || "api";
